//! KDE-style AutoHide state machine and VSync spring physics (`Always` / `Dodge`).
//!
//! Keeps the layer surface anchored at the screen edge while driving a smooth
//! in-buffer slide transition (`hide_progress: 0.0..=1.0`), `HotspotDelay`
//! post-leave hide delays, interactive hit-mask transitions, and Dodge overlap
//! transitions.

use snappy_core::config::{AutoHideMode, Position};
use snappy_core::math::CriticallyDampedSpring;
use snappy_core::state::Rect;

use crate::layout::DockLayout;

/// Smooth time (seconds) for the critically-damped in-buffer slide spring.
pub const HIDE_SPRING_SMOOTH_TIME: f64 = 0.085;
/// Position convergence threshold for `hide_progress` (`0.0..=1.0`).
pub const HIDE_POS_EPS: f64 = 0.002;
/// Velocity convergence threshold for `hide_progress`.
pub const HIDE_VEL_EPS: f64 = 0.01;
/// Hide progress below which pointer clicks/hovers are still accepted (`allows_interaction`).
pub const INTERACTION_PROGRESS_CUTOFF: f64 = 0.35;
/// Delay (ms) before an `AutoHideMode::Always` dock performs its initial startup/reload hide.
pub const STARTUP_AUTOHIDE_DELAY_MS: u32 = 500;

/// Side-effect instructions returned by `AutoHideController` transitions so the
/// Wayland/calloop host can schedule or cancel hide timers and request frame redraws.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AutoHideReaction {
    pub needs_redraw: bool,
    pub schedule_hide_ms: Option<u32>,
    pub cancel_hide: bool,
}

/// Per-output AutoHide controller driving in-buffer slide physics and delays.
#[derive(Debug, Clone)]
pub struct AutoHideController {
    mode: AutoHideMode,
    spring: CriticallyDampedSpring,
    target_hidden: bool,
    manual_hidden: bool,
    menu_open: bool,
    hovered: bool,
    overlapping: bool,
}

impl AutoHideController {
    /// Creates a new controller starting revealed (`hide_progress = 0.0`).
    pub fn new(mode: AutoHideMode) -> Self {
        Self {
            mode,
            spring: CriticallyDampedSpring::from_smooth_time(0.0, HIDE_SPRING_SMOOTH_TIME),
            target_hidden: false,
            manual_hidden: false,
            menu_open: false,
            hovered: false,
            overlapping: false,
        }
    }

    /// Initial timer reaction right after an output surface is created.
    pub fn startup_reaction(&self) -> AutoHideReaction {
        if self.mode == AutoHideMode::Always && !self.hovered {
            AutoHideReaction {
                schedule_hide_ms: Some(STARTUP_AUTOHIDE_DELAY_MS),
                ..Default::default()
            }
        } else {
            AutoHideReaction::default()
        }
    }

    pub fn mode(&self) -> AutoHideMode {
        self.mode
    }

    pub fn is_enabled(&self) -> bool {
        self.mode.is_enabled()
    }

    /// Current normalized hide progress (`0.0` = fully shown, `1.0` = fully off-edge).
    pub fn progress(&self) -> f64 {
        self.spring.value().clamp(0.0, 1.0)
    }

    pub fn target_hidden(&self) -> bool {
        self.target_hidden
    }

    pub fn is_hovered(&self) -> bool {
        self.hovered
    }

    pub fn overlapping(&self) -> bool {
        self.overlapping
    }

    pub fn is_menu_open(&self) -> bool {
        self.menu_open
    }

    fn effective_hidden(&self) -> bool {
        !self.menu_open && (self.manual_hidden || (self.mode.is_enabled() && self.target_hidden))
    }

    /// Returns `true` when hidden (via AutoHide or `toggle_visibility`), even if still sliding.
    pub fn is_hiding(&self) -> bool {
        self.effective_hidden()
    }

    /// Returns `true` when hidden (via AutoHide or `toggle_visibility`) and settled off-edge.
    pub fn is_settled_hidden(&self) -> bool {
        self.effective_hidden() && self.progress() >= 1.0 - HIDE_POS_EPS
    }

    /// Returns `true` while the slide spring is still moving toward its target.
    pub fn is_animating(&self) -> bool {
        let target = self.desired_spring_target();
        !self.spring.is_settled(target, HIDE_POS_EPS, HIDE_VEL_EPS)
    }

    /// Returns `true` when clicks and Snappy magnification should be processed.
    pub fn allows_interaction(&self) -> bool {
        self.progress() < INTERACTION_PROGRESS_CUTOFF
    }

    /// Advances the slide spring by `dt_secs`; returns `true` while still animating.
    pub fn step(&mut self, dt_secs: f64) -> bool {
        let target = self.desired_spring_target();
        if !self.effective_hidden() && self.spring.is_settled(0.0, HIDE_POS_EPS, HIDE_VEL_EPS) {
            return false;
        }
        self.spring
            .step(target, dt_secs, HIDE_POS_EPS, HIDE_VEL_EPS)
    }

    /// Subpixel/logical `(dx, dy)` translation to apply to the pill and items.
    pub fn slide_offset(&self, position: Position, layout: &DockLayout) -> (f32, f32) {
        let p = self.progress() as f32;
        if p <= 0.0 {
            return (0.0, 0.0);
        }
        let travel = (layout.cross_axis_thickness as i32 + layout.edge_padding).max(0) as f32 * p;
        match position {
            Position::Bottom => (0.0, travel),
            Position::Top => (0.0, -travel),
            Position::Left => (-travel, 0.0),
            Position::Right => (travel, 0.0),
        }
    }

    /// Computes the dynamic surface-local input mask matching current hide state:
    /// - Disabled: returns `snappy_input_rect` verbatim.
    /// - Settled hidden: shrinks to the thin `EDGE_TRIGGER_SIZE` screen-edge strip.
    /// - Revealed / sliding: union of `snappy_input_rect` and `edge_hotspot_rect` so
    ///   `edge_padding` contains no dead strip that causes enter/leave flicker.
    pub fn effective_input_rect(
        &self,
        position: Position,
        layout: &DockLayout,
        snappy_input_rect: Rect,
    ) -> Rect {
        if !self.mode.is_enabled() && !self.manual_hidden && self.progress() <= HIDE_POS_EPS {
            return snappy_input_rect;
        }
        let hotspot = layout.edge_hotspot_rect(position);
        if self.is_settled_hidden() {
            if self.mode == AutoHideMode::Never {
                Rect::default()
            } else {
                hotspot
            }
        } else {
            union_rects(snappy_input_rect, hotspot)
        }
    }

    /// Locks the dock open while a context menu is active (`open = true`),
    /// suppressing hiding until `open = false`.
    pub fn set_menu_open(&mut self, open: bool, hide_delay_ms: u32) -> AutoHideReaction {
        if self.menu_open == open {
            return AutoHideReaction::default();
        }
        self.menu_open = open;
        if open {
            self.manual_hidden = false;
            let was_hidden = self.target_hidden || self.progress() > HIDE_POS_EPS;
            self.target_hidden = false;
            AutoHideReaction {
                needs_redraw: was_hidden,
                cancel_hide: true,
                schedule_hide_ms: None,
            }
        } else if self.mode.is_enabled()
            && !self.hovered
            && self.should_hide_when_unhovered()
            && !self.target_hidden
        {
            AutoHideReaction {
                schedule_hide_ms: Some(hide_delay_ms),
                ..Default::default()
            }
        } else {
            AutoHideReaction::default()
        }
    }

    /// Manually toggles dock visibility (`snappy-dock toggle`), even when AutoHide is `Never`.
    pub fn toggle_visibility(&mut self) -> AutoHideReaction {
        if self.menu_open {
            return AutoHideReaction::default();
        }
        if self.effective_hidden() {
            self.manual_hidden = false;
            self.target_hidden = false;
        } else {
            self.manual_hidden = true;
            if self.mode.is_enabled() {
                self.target_hidden = true;
            }
        }
        AutoHideReaction {
            needs_redraw: true,
            cancel_hide: true,
            schedule_hide_ms: None,
        }
    }

    /// Switches or refreshes AutoHide mode on config reload.
    ///
    /// Note: does not short-circuit when `mode` is `Always` or `Dodge` because
    /// `reconfigure_all()` cancels all active timers on config reload.
    pub fn set_mode(&mut self, mode: AutoHideMode, _hide_delay_ms: u32) -> AutoHideReaction {
        if self.mode == AutoHideMode::Never && mode == AutoHideMode::Never {
            return AutoHideReaction::default();
        }
        self.mode = mode;
        match mode {
            AutoHideMode::Never => {
                self.overlapping = false;
                self.manual_hidden = false;
                let was_hidden_or_sliding = self.target_hidden || self.progress() > HIDE_POS_EPS;
                self.target_hidden = false;
                AutoHideReaction {
                    needs_redraw: was_hidden_or_sliding || self.is_animating(),
                    cancel_hide: true,
                    schedule_hide_ms: None,
                }
            }
            AutoHideMode::Always => {
                if self.menu_open {
                    AutoHideReaction {
                        cancel_hide: true,
                        ..Default::default()
                    }
                } else if !self.hovered && !self.target_hidden {
                    AutoHideReaction {
                        schedule_hide_ms: Some(STARTUP_AUTOHIDE_DELAY_MS),
                        ..Default::default()
                    }
                } else if self.hovered && self.target_hidden {
                    self.target_hidden = false;
                    self.manual_hidden = false;
                    AutoHideReaction {
                        needs_redraw: true,
                        cancel_hide: true,
                        schedule_hide_ms: None,
                    }
                } else {
                    AutoHideReaction::default()
                }
            }
            AutoHideMode::Dodge => {
                let should_hide = !self.menu_open && self.overlapping && !self.hovered;
                let changed = self.target_hidden != should_hide;
                self.target_hidden = should_hide;
                if !should_hide {
                    self.manual_hidden = false;
                }
                AutoHideReaction {
                    needs_redraw: changed || self.is_animating(),
                    cancel_hide: true,
                    schedule_hide_ms: None,
                }
            }
        }
    }

    /// Handles Wayland pointer entry onto either the dock pill or the edge hotspot.
    ///
    /// Bumping the edge strip always reveals the dock immediately (`needs_redraw: true`),
    /// and any pending post-leave hide timer is cancelled.
    pub fn on_pointer_enter(&mut self) -> AutoHideReaction {
        let was_hovered = self.hovered;
        self.hovered = true;
        if !self.mode.is_enabled() {
            return AutoHideReaction::default();
        }

        if self.target_hidden || self.manual_hidden {
            self.target_hidden = false;
            self.manual_hidden = false;
            AutoHideReaction {
                needs_redraw: true,
                cancel_hide: true,
                schedule_hide_ms: None,
            }
        } else {
            AutoHideReaction {
                cancel_hide: !was_hovered,
                ..Default::default()
            }
        }
    }

    /// Handles Wayland pointer leaving the dock / hotspot surface.
    ///
    /// Schedules hide after `hide_delay_ms` (`HotspotDelay`) when unhovered hide conditions apply.
    pub fn on_pointer_leave(&mut self, hide_delay_ms: u32) -> AutoHideReaction {
        self.hovered = false;
        if !self.mode.is_enabled() || self.menu_open {
            return AutoHideReaction::default();
        }

        if self.should_hide_when_unhovered() && !self.target_hidden {
            AutoHideReaction {
                schedule_hide_ms: Some(hide_delay_ms),
                ..Default::default()
            }
        } else {
            AutoHideReaction::default()
        }
    }

    /// Called when the `HotspotDelay` hide timer expires.
    pub fn on_hide_timeout(&mut self) -> AutoHideReaction {
        if self.mode.is_enabled()
            && !self.menu_open
            && !self.hovered
            && self.should_hide_when_unhovered()
            && !self.target_hidden
        {
            self.target_hidden = true;
            AutoHideReaction {
                needs_redraw: true,
                ..Default::default()
            }
        } else {
            AutoHideReaction::default()
        }
    }

    /// Updates window-overlap state for `AutoHideMode::Dodge`.
    pub fn set_overlapping(&mut self, overlapping: bool) -> AutoHideReaction {
        let was_overlapping = self.overlapping;
        self.overlapping = overlapping;
        if self.mode != AutoHideMode::Dodge {
            return AutoHideReaction::default();
        }

        if overlapping {
            if !self.menu_open && !self.hovered && !self.target_hidden {
                self.target_hidden = true;
                AutoHideReaction {
                    needs_redraw: true,
                    cancel_hide: true,
                    schedule_hide_ms: None,
                }
            } else {
                AutoHideReaction::default()
            }
        } else if !was_overlapping {
            AutoHideReaction::default()
        } else {
            self.manual_hidden = false;
            let mut reaction = AutoHideReaction {
                cancel_hide: true,
                ..Default::default()
            };
            if self.target_hidden {
                self.target_hidden = false;
                reaction.needs_redraw = true;
            }
            reaction
        }
    }

    fn desired_spring_target(&self) -> f64 {
        if self.effective_hidden() { 1.0 } else { 0.0 }
    }

    fn should_hide_when_unhovered(&self) -> bool {
        match self.mode {
            AutoHideMode::Never => false,
            AutoHideMode::Always => true,
            AutoHideMode::Dodge => self.overlapping,
        }
    }
}

fn union_rects(a: Rect, b: Rect) -> Rect {
    let a_empty = a.width <= 0 || a.height <= 0;
    let b_empty = b.width <= 0 || b.height <= 0;
    match (a_empty, b_empty) {
        (true, true) => Rect::default(),
        (true, false) => b,
        (false, true) => a,
        (false, false) => {
            let x0 = a.x.min(b.x);
            let y0 = a.y.min(b.y);
            let x1 = (a.x + a.width).max(b.x + b.width);
            let y1 = (a.y + a.height).max(b.y + b.height);
            Rect::new(x0, y0, (x1 - x0).max(0), (y1 - y0).max(0))
        }
    }
}

#[cfg(test)]
mod tests {
    use snappy_core::config::{DockConfig, DockMode, Margins};

    use super::*;
    use crate::layout::{DisplayItem, EDGE_TRIGGER_SIZE};

    fn test_layout(position: Position, edge_margin: u32) -> DockLayout {
        let cfg = DockConfig {
            mode: DockMode::Snappy,
            autohide_mode: AutoHideMode::Dodge,
            position,
            icon_size: 40,
            magnification: 0.4,
            margins: Margins {
                top: edge_margin,
                bottom: edge_margin,
                left: edge_margin,
                right: edge_margin,
            },
            ..DockConfig::default()
        };
        DockLayout::compute(&cfg, vec![DisplayItem::Launcher], None)
    }

    fn settle(ctrl: &mut AutoHideController) {
        for _ in 0..120 {
            if !ctrl.step(1.0 / 60.0) {
                break;
            }
        }
    }

    #[test]
    fn never_mode_stays_revealed_and_ignores_hover_overlap() {
        let mut ctrl = AutoHideController::new(AutoHideMode::Never);
        assert_eq!(ctrl.startup_reaction(), AutoHideReaction::default());
        assert_eq!(ctrl.on_pointer_enter(), AutoHideReaction::default());
        assert_eq!(ctrl.on_pointer_leave(300), AutoHideReaction::default());
        assert_eq!(ctrl.set_overlapping(true), AutoHideReaction::default());
        assert!(!ctrl.target_hidden());
        assert!(!ctrl.is_settled_hidden());
        assert!(ctrl.allows_interaction());
        assert_eq!(ctrl.progress(), 0.0);

        let layout = test_layout(Position::Bottom, 0);
        let input = Rect::new(10, 20, 80, 60);
        assert_eq!(
            ctrl.effective_input_rect(Position::Bottom, &layout, input),
            input
        );
    }

    #[test]
    fn always_mode_immediate_edge_reveal_hotspot_delay_hide_and_reload() {
        let mut ctrl = AutoHideController::new(AutoHideMode::Always);
        assert_eq!(
            ctrl.startup_reaction().schedule_hide_ms,
            Some(STARTUP_AUTOHIDE_DELAY_MS)
        );
        assert!(ctrl.on_hide_timeout().needs_redraw);
        assert!(ctrl.target_hidden());

        settle(&mut ctrl);
        assert!(ctrl.is_settled_hidden());
        assert!(!ctrl.allows_interaction());
        assert!(!ctrl.is_animating());

        let layout = test_layout(Position::Bottom, 8);
        let snappy_rect = layout.pill_rect;
        assert_eq!(
            ctrl.effective_input_rect(Position::Bottom, &layout, snappy_rect),
            layout.edge_hotspot_rect(Position::Bottom)
        );

        // Entering the 4px hotspot reveals immediately without delay.
        let enter = ctrl.on_pointer_enter();
        assert!(enter.needs_redraw);
        assert!(enter.cancel_hide);
        assert_eq!(enter.schedule_hide_ms, None);
        assert!(!ctrl.target_hidden());

        settle(&mut ctrl);
        assert!(!ctrl.is_settled_hidden());
        assert!(ctrl.allows_interaction());
        let expanded = ctrl.effective_input_rect(Position::Bottom, &layout, snappy_rect);
        assert_eq!(expanded.x, snappy_rect.x);
        assert_eq!(expanded.width, snappy_rect.width);
        assert_eq!(expanded.y + expanded.height, layout.surface_height as i32);
        assert!(expanded.height >= snappy_rect.height + layout.edge_padding);

        // Leaving schedules hide after HotspotDelay (300ms).
        let leave = ctrl.on_pointer_leave(300);
        assert_eq!(leave.schedule_hide_ms, Some(300));
        assert!(ctrl.on_hide_timeout().needs_redraw);

        // Re-entering mid-slide reveals immediately and cancels hide.
        assert!(ctrl.step(1.0 / 60.0));
        assert!(!ctrl.is_settled_hidden());
        let reenter = ctrl.on_pointer_enter();
        assert!(reenter.needs_redraw);
        assert!(reenter.cancel_hide);
        assert!(!ctrl.target_hidden());

        // Leaving while unhovered schedules post-leave HotspotDelay hide.
        assert_eq!(ctrl.on_pointer_leave(300).schedule_hide_ms, Some(300));

        // Config reload while already Always and unhovered+revealed re-schedules startup hide
        // because reconfigure_all() cancels existing timers.
        settle(&mut ctrl);
        assert!(!ctrl.target_hidden());
        let reload = ctrl.set_mode(AutoHideMode::Always, 300);
        assert_eq!(reload.schedule_hide_ms, Some(STARTUP_AUTOHIDE_DELAY_MS));
    }

    #[test]
    fn dodge_mode_reacts_to_overlap_empty_workspace_and_hotspot_leave() {
        let mut ctrl = AutoHideController::new(AutoHideMode::Dodge);
        assert_eq!(ctrl.startup_reaction(), AutoHideReaction::default());

        // Tiled/floating overlap hides immediately when not hovered.
        let hide_react = ctrl.set_overlapping(true);
        assert!(hide_react.needs_redraw);
        assert!(hide_react.cancel_hide);
        assert!(ctrl.target_hidden());
        settle(&mut ctrl);
        assert!(ctrl.is_settled_hidden());

        // Hover edge hotspot -> reveals immediately.
        let reveal = ctrl.on_pointer_enter();
        assert!(reveal.needs_redraw);
        assert!(reveal.cancel_hide);
        assert!(!ctrl.target_hidden());

        // Leaving while overlapping schedules hide after HotspotDelay.
        let leave = ctrl.on_pointer_leave(300);
        assert_eq!(leave.schedule_hide_ms, Some(300));

        // If workspace becomes empty before hide timeout fires, cancel hide and remain revealed.
        let empty = ctrl.set_overlapping(false);
        assert!(empty.cancel_hide);
        assert!(!empty.needs_redraw);
        assert!(!ctrl.on_hide_timeout().needs_redraw);
        assert!(!ctrl.target_hidden());

        // If hidden due to overlap and window moves off / workspace empties, reveal immediately.
        assert!(ctrl.set_overlapping(true).needs_redraw);
        settle(&mut ctrl);
        let unoverlap = ctrl.set_overlapping(false);
        assert!(unoverlap.needs_redraw);
        assert!(!ctrl.target_hidden());
    }

    #[test]
    fn slide_offset_directions_cover_all_four_edges() {
        let mut ctrl = AutoHideController::new(AutoHideMode::Always);
        assert!(ctrl.on_hide_timeout().needs_redraw);
        settle(&mut ctrl);
        let p = ctrl.progress() as f32;
        assert!(p > 0.99);

        for pos in [
            Position::Bottom,
            Position::Top,
            Position::Left,
            Position::Right,
        ] {
            let layout = test_layout(pos, 10);
            let travel = (layout.cross_axis_thickness + 10) as f32 * p;
            let (dx, dy) = ctrl.slide_offset(pos, &layout);
            match pos {
                Position::Bottom => assert!((dx == 0.0) && (dy - travel).abs() < 0.01),
                Position::Top => assert!((dx == 0.0) && (dy + travel).abs() < 0.01),
                Position::Left => assert!((dx + travel).abs() < 0.01 && (dy == 0.0)),
                Position::Right => assert!((dx - travel).abs() < 0.01 && (dy == 0.0)),
            }
            let hotspot = ctrl.effective_input_rect(pos, &layout, layout.pill_rect);
            assert!(hotspot.width == EDGE_TRIGGER_SIZE || hotspot.height == EDGE_TRIGGER_SIZE);
            match pos {
                Position::Bottom | Position::Top => {
                    assert_eq!(hotspot.x, layout.pill_rect.x);
                    assert_eq!(hotspot.width, layout.pill_rect.width);
                }
                Position::Left | Position::Right => {
                    assert_eq!(hotspot.y, layout.pill_rect.y);
                    assert_eq!(hotspot.height, layout.pill_rect.height);
                }
            }
        }
    }

    #[test]
    fn menu_open_suppresses_hiding_and_toggle_works_across_modes() {
        let mut dodge = AutoHideController::new(AutoHideMode::Dodge);
        assert!(dodge.set_menu_open(true, 300).cancel_hide);
        assert!(dodge.is_menu_open());
        // While menu is open, leaving, overlap, and timeout do not hide.
        assert_eq!(dodge.on_pointer_leave(300), AutoHideReaction::default());
        assert_eq!(dodge.set_overlapping(true), AutoHideReaction::default());
        assert_eq!(dodge.on_hide_timeout(), AutoHideReaction::default());
        assert!(!dodge.target_hidden());

        // Closing menu while unhovered + overlapping schedules HotspotDelay hide.
        let close = dodge.set_menu_open(false, 300);
        assert_eq!(close.schedule_hide_ms, Some(300));
        assert!(dodge.on_hide_timeout().needs_redraw);
        settle(&mut dodge);
        assert!(dodge.is_settled_hidden());

        // `toggle_visibility` works in `Never` mode as well!
        let mut never = AutoHideController::new(AutoHideMode::Never);
        assert!(never.toggle_visibility().needs_redraw);
        settle(&mut never);
        assert!(never.is_settled_hidden());
        assert!(never.toggle_visibility().needs_redraw);
        settle(&mut never);
        assert!(!never.is_settled_hidden());
    }

    #[test]
    fn pointer_leave_mid_autohide_slide_schedules_rehide_cleanly() {
        let mut ctrl = AutoHideController::new(AutoHideMode::Always);
        assert!(ctrl.on_hide_timeout().needs_redraw);
        settle(&mut ctrl);
        assert!(ctrl.is_settled_hidden());

        // Bump edge hotspot -> begins sliding in.
        assert!(ctrl.on_pointer_enter().needs_redraw);
        for _ in 0..4 {
            assert!(ctrl.step(1.0 / 60.0));
        }
        let mid_progress = ctrl.progress();
        assert!(mid_progress > 0.05 && mid_progress < 0.95);

        // Pointer leaves mid-slide -> schedules HotspotDelay without snapping.
        let leave = ctrl.on_pointer_leave(300);
        assert_eq!(leave.schedule_hide_ms, Some(300));
        assert!(!ctrl.target_hidden());

        // Slide-in finishes while timer is pending, then timeout slides dock back off-edge.
        settle(&mut ctrl);
        assert!(!ctrl.is_settled_hidden());
        assert!(ctrl.on_hide_timeout().needs_redraw);
        assert!(ctrl.target_hidden());
        settle(&mut ctrl);
        assert!(ctrl.is_settled_hidden());
    }

    #[test]
    fn dodge_mode_preserves_manual_toggle_hide_on_redundant_non_overlap() {
        let mut ctrl = AutoHideController::new(AutoHideMode::Dodge);
        assert!(!ctrl.is_hiding());

        // Manually hide on an unoverlapped workspace via `snappy-dock toggle`.
        assert!(ctrl.toggle_visibility().needs_redraw);
        assert!(ctrl.is_hiding());
        settle(&mut ctrl);
        assert!(ctrl.is_settled_hidden());

        // Unrelated WM events re-evaluating `set_overlapping(false)` must NOT reveal it.
        assert_eq!(ctrl.set_overlapping(false), AutoHideReaction::default());
        assert!(ctrl.is_hiding());
        assert!(ctrl.is_settled_hidden());

        // Real overlap transition `true -> false` reveals normally.
        let _ = ctrl.set_overlapping(true);
        let unoverlap = ctrl.set_overlapping(false);
        assert!(unoverlap.needs_redraw);
        assert!(unoverlap.cancel_hide);
        assert!(!ctrl.is_hiding());
    }
}
