//! Zero-allocation Snappy magnification state, VSync springs, `ContractDelay`,
//! pre-ghosting pointer guard, dynamic input mask calculation, and z-order hit-testing.

use snappy_core::config::{DockConfig, DockMode, Position};
use snappy_core::math::{CriticallyDampedSpring, MagnificationLayout};
use snappy_core::state::Rect;

use crate::layout::{DisplayItem, DockLayout, FRect, HitKind, HitResult, curve_params_for_config};

const SPRING_SMOOTH_TIME: f64 = 0.08;
const SCALE_POS_EPS: f64 = 0.0005;
const SCALE_VEL_EPS: f64 = 0.005;
const DISP_POS_EPS: f64 = 0.05;
const DISP_VEL_EPS: f64 = 0.5;
const LIFT_FACTOR: f32 = 0.85;
const INPUT_EXPAND_PAD: f64 = 2.0;

/// Per-item spring-animated geometry computed for the current frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnimatedItem {
    pub scale: f32,
    pub main_disp: f32,
    pub lift: f32,
    pub icon_bg_rect: FRect,
    pub icon_rect: FRect,
    pub dot_offset: (f32, f32),
}

/// Side-effect instructions returned by pointer handlers for the Wayland/calloop host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PointerAction {
    pub needs_redraw: bool,
    pub schedule_contract_ms: Option<u32>,
    pub cancel_contract: bool,
    pub schedule_hide_ms: Option<u32>,
    pub cancel_hide: bool,
}

impl PointerAction {
    /// Merges an [`AutoHideReaction`] into this pointer action.
    pub fn merge(self, reaction: crate::autohide::AutoHideReaction) -> Self {
        Self {
            needs_redraw: self.needs_redraw || reaction.needs_redraw,
            schedule_contract_ms: self.schedule_contract_ms,
            cancel_contract: self.cancel_contract,
            schedule_hide_ms: reaction.schedule_hide_ms.or(self.schedule_hide_ms),
            cancel_hide: self.cancel_hide || reaction.cancel_hide,
        }
    }
}

/// Preallocated, zero-allocation per-output Snappy magnification animator.
#[derive(Debug, Clone)]
pub struct SnappyAnimator {
    scale_springs: Vec<CriticallyDampedSpring>,
    disp_springs: Vec<CriticallyDampedSpring>,
    growth_spring: CriticallyDampedSpring,
    mag_layout: MagnificationLayout,
    animated_items: Vec<AnimatedItem>,
    z_order: Vec<usize>,
    animated_pill_rect: FRect,
    input_rect: Rect,
    pointer_active: bool,
    pointer_axis: Option<f64>,
    contract_pending: bool,
    frozen_item: Option<(usize, f64)>,
}

impl Default for SnappyAnimator {
    fn default() -> Self {
        Self::new()
    }
}

impl SnappyAnimator {
    /// Creates a new `SnappyAnimator` with small default preallocated buffers.
    pub fn new() -> Self {
        Self::with_capacity(24)
    }

    /// Creates a new `SnappyAnimator` preallocated for `capacity` dock items.
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            scale_springs: Vec::with_capacity(capacity),
            disp_springs: Vec::with_capacity(capacity),
            growth_spring: CriticallyDampedSpring::from_smooth_time(0.0, SPRING_SMOOTH_TIME),
            mag_layout: MagnificationLayout::with_capacity(capacity),
            animated_items: Vec::with_capacity(capacity),
            z_order: Vec::with_capacity(capacity),
            animated_pill_rect: FRect::new(0.0, 0.0, 0.0, 0.0),
            input_rect: Rect::new(0, 0, 0, 0),
            pointer_active: false,
            pointer_axis: None,
            contract_pending: false,
            frozen_item: None,
        }
    }

    /// Synchronizes preallocated buffers with `layout` (when item count or layout changes).
    pub fn sync_layout(&mut self, cfg: &DockConfig, layout: &DockLayout) {
        let n = layout.items.len();
        if self.scale_springs.len() != n {
            self.scale_springs.clear();
            self.disp_springs.clear();
            for _ in 0..n {
                self.scale_springs
                    .push(CriticallyDampedSpring::from_smooth_time(1.0, SPRING_SMOOTH_TIME));
                self.disp_springs
                    .push(CriticallyDampedSpring::from_smooth_time(0.0, SPRING_SMOOTH_TIME));
            }
            self.growth_spring.set_value(0.0);
        }

        if self.mag_layout.scales.capacity() < n {
            self.mag_layout = MagnificationLayout::with_capacity(n);
        }
        if self.animated_items.capacity() < n {
            self.animated_items
                .reserve(n - self.animated_items.capacity());
        }
        if self.z_order.capacity() < n {
            self.z_order.reserve(n - self.z_order.capacity());
        }

        if cfg.mode != DockMode::Snappy || cfg.magnification <= 0.0 || n == 0 {
            self.pointer_active = false;
            self.pointer_axis = None;
            self.contract_pending = false;
            self.frozen_item = None;
            for s in &mut self.scale_springs {
                s.set_value(1.0);
            }
            for s in &mut self.disp_springs {
                s.set_value(0.0);
            }
            self.growth_spring.set_value(0.0);
        } else if let Some((idx, _)) = self.frozen_item
            && idx >= n
        {
            self.frozen_item = None;
        }

        let _ = self.step(cfg, layout, 0.0);
    }

    /// Immediately resets pointer state and snaps all springs back to resting geometry.
    pub fn reset(&mut self, cfg: &DockConfig, layout: &DockLayout) {
        self.pointer_active = false;
        self.pointer_axis = None;
        self.contract_pending = false;
        self.frozen_item = None;
        self.growth_spring.set_value(0.0);
        for s in &mut self.scale_springs {
            s.set_value(1.0);
        }
        for s in &mut self.disp_springs {
            s.set_value(0.0);
        }
        self.sync_layout(cfg, layout);
        self.input_rect = layout.pill_rect;
    }

    /// Freezes Snappy magnification while a context menu is open for `item_index`,
    /// holding the clicked item at `>= 1.15` (clamped by max scale) per `DockItem.qml`.
    pub fn freeze_for_menu(&mut self, cfg: &DockConfig, item_index: usize) {
        if cfg.mode != DockMode::Snappy
            || cfg.magnification <= 0.0
            || item_index >= self.scale_springs.len()
        {
            return;
        }
        let max_scale = 1.0 + cfg.magnification.clamp(0.0, 2.0);
        let current = self.scale_springs[item_index].value();
        let frozen_scale = current.max(1.15).min(max_scale);
        self.scale_springs[item_index].set_value(frozen_scale);
        self.frozen_item = Some((item_index, frozen_scale));
        self.pointer_active = false;
        self.contract_pending = false;
    }

    /// Unfreezes Snappy magnification after a context menu closes. Returns `true` if unfrozen.
    pub fn unfreeze_menu(&mut self) -> bool {
        if self.frozen_item.take().is_some() {
            self.pointer_active = false;
            self.pointer_axis = None;
            self.contract_pending = false;
            true
        } else {
            false
        }
    }

    /// Returns `true` while magnification scales are frozen for an open context menu.
    pub fn is_frozen(&self) -> bool {
        self.frozen_item.is_some()
    }

    /// Returns the current integer-rounded icon background bounding box for `item_index`
    /// (suitable for anchoring tooltips or context menus cleanly above the lifted icon).
    pub fn animated_icon_bg_rect(&self, layout: &DockLayout, item_index: usize) -> Option<Rect> {
        if let Some(anim) = self.animated_items.get(item_index) {
            let r = anim.icon_bg_rect;
            return Some(Rect::new(
                r.x.round() as i32,
                r.y.round() as i32,
                r.w.round().max(1.0) as i32,
                r.h.round().max(1.0) as i32,
            ));
        }
        layout.items.get(item_index).map(|it| it.icon_bg_rect)
    }

    /// Processes pointer enter/motion at logical `(x, y)` inside the surface.
    pub fn on_pointer_motion(
        &mut self,
        cfg: &DockConfig,
        layout: &DockLayout,
        x: f64,
        y: f64,
    ) -> PointerAction {
        if self.frozen_item.is_some() {
            return PointerAction::default();
        }
        if cfg.mode != DockMode::Snappy
            || cfg.magnification <= 0.0
            || layout.items.is_empty()
            || !x.is_finite()
            || !y.is_finite()
        {
            return PointerAction::default();
        }

        let vertical = cfg.position.is_vertical();
        let axis_margin = cfg.icon_size as f64 * 0.75;
        let axis_pos = if vertical {
            y - layout.content_origin.1 as f64
        } else {
            x - layout.content_origin.0 as f64
        };
        let axis_size = if vertical {
            layout.content_size.1 as f64
        } else {
            layout.content_size.0 as f64
        };

        let in_active_zone = if !self.pointer_active {
            // Pre-ghosting guard: cross-axis must enter the resting pill before magnifying.
            let in_cross = if vertical {
                x >= layout.pill_rect.x as f64
                    && x <= (layout.pill_rect.x + layout.pill_rect.width) as f64
            } else {
                y >= layout.pill_rect.y as f64
                    && y <= (layout.pill_rect.y + layout.pill_rect.height) as f64
            };
            let in_main =
                axis_size > 0.0 && axis_pos >= -axis_margin && axis_pos <= axis_size + axis_margin;
            in_cross && in_main
        } else {
            // Already active: allow cursor across expanded input area / lifted icons.
            let in_cross = if vertical {
                x >= self.input_rect.x as f64
                    && x <= (self.input_rect.x + self.input_rect.width) as f64
            } else {
                y >= self.input_rect.y as f64
                    && y <= (self.input_rect.y + self.input_rect.height) as f64
            };
            let extra_main = self.growth_spring.value().max(0.0) * 0.5
                + cfg.icon_size as f64 * cfg.magnification.clamp(0.0, 2.0) * 0.5;
            let in_main = axis_size > 0.0
                && axis_pos >= -(axis_margin + extra_main)
                && axis_pos <= axis_size + axis_margin + extra_main;
            in_cross && in_main
        };

        if in_active_zone {
            let cancel_contract = self.contract_pending;
            self.pointer_active = true;
            self.contract_pending = false;
            self.pointer_axis = Some(axis_pos);
            return PointerAction {
                needs_redraw: true,
                cancel_contract,
                ..Default::default()
            };
        }

        if self.pointer_active {
            self.pointer_active = false;
            if cfg.contract_delay > 0 {
                self.contract_pending = true;
                return PointerAction {
                    schedule_contract_ms: Some(cfg.contract_delay),
                    ..Default::default()
                };
            }
            self.pointer_axis = None;
            return PointerAction {
                needs_redraw: true,
                ..Default::default()
            };
        }

        PointerAction::default()
    }

    /// Processes pointer leave from the dock surface.
    pub fn on_pointer_leave(&mut self, cfg: &DockConfig) -> PointerAction {
        if self.frozen_item.is_some() {
            return PointerAction::default();
        }
        if cfg.mode != DockMode::Snappy || cfg.magnification <= 0.0 {
            return PointerAction::default();
        }

        self.pointer_active = false;
        if self.pointer_axis.is_some() {
            if cfg.contract_delay > 0 {
                self.contract_pending = true;
                return PointerAction {
                    schedule_contract_ms: Some(cfg.contract_delay),
                    ..Default::default()
                };
            }
            self.pointer_axis = None;
            return PointerAction {
                needs_redraw: true,
                ..Default::default()
            };
        }

        PointerAction::default()
    }

    /// Fires when the `ContractDelay` timer expires; clears target so springs contract.
    pub fn on_contract_timeout(&mut self) -> bool {
        if self.contract_pending && !self.pointer_active {
            self.contract_pending = false;
            self.pointer_axis = None;
            return true;
        }
        false
    }

    /// Returns `true` while `ContractDelay` is pending before Snappy contraction.
    pub fn is_contract_pending(&self) -> bool {
        self.contract_pending
    }

    /// Advances all springs by `dt` seconds and updates animated geometry, z-order,
    /// and input region **with zero heap allocations**.
    ///
    /// Returns `true` while any spring is still animating.
    pub fn step(&mut self, cfg: &DockConfig, layout: &DockLayout, dt: f64) -> bool {
        let n = layout.items.len();
        if n != self.scale_springs.len() {
            self.sync_layout(cfg, layout);
            return false;
        }

        self.animated_items.clear();
        self.z_order.clear();

        if n == 0 {
            self.growth_spring.set_value(0.0);
            self.animated_pill_rect = FRect::new(
                layout.pill_rect.x as f32,
                layout.pill_rect.y as f32,
                layout.pill_rect.width as f32,
                layout.pill_rect.height as f32,
            );
            self.input_rect = layout.pill_rect;
            return false;
        }

        let snappy_enabled = cfg.mode == DockMode::Snappy && cfg.magnification > 0.0;
        let pointer_axis = if snappy_enabled {
            self.pointer_axis
        } else {
            None
        };
        let params = curve_params_for_config(cfg);
        self.mag_layout
            .compute(n, pointer_axis, &params, cfg.alignment, cfg.full_width);

        let frozen = self.frozen_item;
        let mut still_animating = false;
        if let Some((frozen_idx, frozen_scale)) = frozen {
            if frozen_idx < n {
                self.scale_springs[frozen_idx].set_value(frozen_scale);
            }
        } else {
            for i in 0..n {
                let target_scale = self.mag_layout.scales[i];
                let target_disp = self.mag_layout.displacements[i];
                if self.scale_springs[i].step(target_scale, dt, SCALE_POS_EPS, SCALE_VEL_EPS) {
                    still_animating = true;
                }
                if self.disp_springs[i].step(target_disp, dt, DISP_POS_EPS, DISP_VEL_EPS) {
                    still_animating = true;
                }
            }

            let target_growth = if cfg.full_width {
                0.0
            } else {
                self.mag_layout.total_growth.max(0.0)
            };
            if self
                .growth_spring
                .step(target_growth, dt, DISP_POS_EPS, DISP_VEL_EPS)
            {
                still_animating = true;
            }
        }

        let p = layout.pill_rect;
        let growth = self.growth_spring.value().max(0.0) as f32;
        self.animated_pill_rect = if cfg.full_width {
            FRect::new(p.x as f32, p.y as f32, p.width as f32, p.height as f32)
        } else if cfg.position.is_vertical() {
            let max_h = layout.surface_height as f32;
            let h = (p.height as f32 + growth).min(max_h);
            let y = (p.y as f32 - (h - p.height as f32) * 0.5).clamp(0.0, (max_h - h).max(0.0));
            FRect::new(p.x as f32, y, p.width as f32, h)
        } else {
            let max_w = layout.surface_width as f32;
            let w = (p.width as f32 + growth).min(max_w);
            let x = (p.x as f32 - (w - p.width as f32) * 0.5).clamp(0.0, (max_w - w).max(0.0));
            FRect::new(x, p.y as f32, w, p.height as f32)
        };

        let icon_size = cfg.icon_size as f32;
        for i in 0..n {
            let scale = self.scale_springs[i].value() as f32;
            let main_disp = self.disp_springs[i].value() as f32;
            let lift = (scale - 1.0) * icon_size * LIFT_FACTOR;

            let (dx_bg, dy_bg, dot_offset) = match cfg.position {
                Position::Bottom => (main_disp, -lift, (main_disp, 0.0)),
                Position::Top => (main_disp, lift, (main_disp, 0.0)),
                Position::Left => (lift, main_disp, (0.0, main_disp)),
                Position::Right => (-lift, main_disp, (0.0, main_disp)),
            };

            let rest_bg = layout.items[i].icon_bg_rect;
            let bg_cx = rest_bg.x as f32 + rest_bg.width as f32 * 0.5 + dx_bg;
            let bg_cy = rest_bg.y as f32 + rest_bg.height as f32 * 0.5 + dy_bg;
            let scaled_bg_w = rest_bg.width as f32 * scale;
            let scaled_bg_h = rest_bg.height as f32 * scale;
            let icon_bg_rect = FRect::new(
                bg_cx - scaled_bg_w * 0.5,
                bg_cy - scaled_bg_h * 0.5,
                scaled_bg_w,
                scaled_bg_h,
            );

            let rest_icon = layout.items[i].icon_rect;
            let scaled_icon_w = rest_icon.width as f32 * scale;
            let scaled_icon_h = rest_icon.height as f32 * scale;
            let icon_rect = FRect::new(
                bg_cx - scaled_icon_w * 0.5,
                bg_cy - scaled_icon_h * 0.5,
                scaled_icon_w,
                scaled_icon_h,
            );

            self.animated_items.push(AnimatedItem {
                scale,
                main_disp,
                lift,
                icon_bg_rect,
                icon_rect,
                dot_offset,
            });
            self.z_order.push(i);
        }

        // In-place insertion sort by ascending scale (painter's order, zero allocations).
        for i in 1..self.z_order.len() {
            let key_idx = self.z_order[i];
            let key_scale = self.animated_items[key_idx].scale;
            let mut j = i;
            while j > 0 && self.animated_items[self.z_order[j - 1]].scale > key_scale {
                self.z_order[j] = self.z_order[j - 1];
                j -= 1;
            }
            self.z_order[j] = key_idx;
        }

        self.input_rect = if !self.pointer_active
            && !self.contract_pending
            && !still_animating
            && self.is_at_rest()
        {
            layout.pill_rect
        } else {
            self.compute_expanded_input_rect(layout)
        };

        still_animating
    }

    fn compute_expanded_input_rect(&self, layout: &DockLayout) -> Rect {
        let mut min_x = self.animated_pill_rect.x as f64;
        let mut min_y = self.animated_pill_rect.y as f64;
        let mut max_x = (self.animated_pill_rect.x + self.animated_pill_rect.w) as f64;
        let mut max_y = (self.animated_pill_rect.y + self.animated_pill_rect.h) as f64;

        for item in &self.animated_items {
            let r = item.icon_bg_rect;
            min_x = min_x.min(r.x as f64 - INPUT_EXPAND_PAD);
            min_y = min_y.min(r.y as f64 - INPUT_EXPAND_PAD);
            max_x = max_x.max((r.x + r.w) as f64 + INPUT_EXPAND_PAD);
            max_y = max_y.max((r.y + r.h) as f64 + INPUT_EXPAND_PAD);
        }

        let surf_w = layout.surface_width as i32;
        let surf_h = layout.surface_height as i32;
        let x0 = (min_x.floor() as i32).clamp(0, surf_w);
        let y0 = (min_y.floor() as i32).clamp(0, surf_h);
        let x1 = (max_x.ceil() as i32).clamp(x0, surf_w);
        let y1 = (max_y.ceil() as i32).clamp(y0, surf_h);

        Rect::new(x0, y0, x1 - x0, y1 - y0)
    }

    /// Returns `true` when all springs are at their resting values (`scale=1`, `disp=0`, `growth=0`).
    pub fn is_at_rest(&self) -> bool {
        self.growth_spring.is_settled(0.0, DISP_POS_EPS, DISP_VEL_EPS)
            && self
                .scale_springs
                .iter()
                .all(|s| s.is_settled(1.0, SCALE_POS_EPS, SCALE_VEL_EPS))
            && self
                .disp_springs
                .iter()
                .all(|s| s.is_settled(0.0, DISP_POS_EPS, DISP_VEL_EPS))
    }

    /// Returns `true` if the pointer is actively tracked on the dock or holding `ContractDelay`.
    pub fn is_magnifying(&self) -> bool {
        self.pointer_active || self.contract_pending
    }

    /// Hit-tests `(x, y)` against animated (lifted/scaled) item icons in reverse z-order
    /// (largest/topmost icon first) as well as displaced resting dot cells.
    pub fn hit_test(&self, layout: &DockLayout, x: f64, y: f64) -> Option<HitResult> {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        if self.animated_items.len() != layout.items.len() {
            return layout.hit_test(x, y);
        }

        for &idx in self.z_order.iter().rev() {
            let anim = &self.animated_items[idx];
            let item_layout = &layout.items[idx];

            let bg = anim.icon_bg_rect;
            let in_bg = x >= bg.x as f64
                && x < (bg.x + bg.w) as f64
                && y >= bg.y as f64
                && y < (bg.y + bg.h) as f64;

            let cell = item_layout.cell_rect;
            let cx0 = cell.x as f64 + anim.dot_offset.0 as f64;
            let cy0 = cell.y as f64 + anim.dot_offset.1 as f64;
            let in_cell = x >= cx0
                && x < cx0 + cell.width as f64
                && y >= cy0
                && y < cy0 + cell.height as f64;

            if in_bg || in_cell {
                let kind = match item_layout.item {
                    DisplayItem::Launcher => HitKind::Launcher,
                    DisplayItem::App(_) => HitKind::App,
                };
                return Some(HitResult {
                    item_index: idx,
                    kind,
                });
            }
        }

        None
    }

    pub fn animated_items(&self) -> &[AnimatedItem] {
        &self.animated_items
    }

    pub fn z_order(&self) -> &[usize] {
        &self.z_order
    }

    pub fn animated_pill_rect(&self) -> FRect {
        self.animated_pill_rect
    }

    pub fn input_rect(&self) -> Rect {
        self.input_rect
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use snappy_core::state::{DockItem, WindowInfo};

    fn make_app(class_name: &str, active: bool) -> DisplayItem {
        DisplayItem::App(DockItem {
            class_name: class_name.to_string(),
            icon: class_name.to_string(),
            title: class_name.to_string(),
            primary_window_id: Some("0x1".to_string()),
            is_pinned: true,
            is_active: active,
            instances: vec![WindowInfo {
                id: "0x1".to_string(),
                class_name: class_name.to_string(),
                active,
                ..WindowInfo::default()
            }],
        })
    }

    fn snappy_cfg(pos: Position) -> DockConfig {
        DockConfig {
            mode: DockMode::Snappy,
            position: pos,
            icon_size: 48,
            icon_spacing: 2,
            magnification: 0.78,
            spread: 3,
            rise_spacing: 1.0,
            contract_delay: 0,
            ..DockConfig::default()
        }
    }

    fn sample_items() -> Vec<DisplayItem> {
        vec![
            DisplayItem::Launcher,
            make_app("kitty", true),
            make_app("firefox", false),
            make_app("zed", false),
            make_app("nautilus", false),
        ]
    }

    #[test]
    fn lift_direction_across_all_four_edges_keeps_dots_on_pill_edge() {
        for pos in [
            Position::Bottom,
            Position::Top,
            Position::Left,
            Position::Right,
        ] {
            let cfg = snappy_cfg(pos);
            let layout = DockLayout::compute(&cfg, sample_items(), None);
            let mut anim = SnappyAnimator::with_capacity(layout.items.len());
            anim.sync_layout(&cfg, &layout);

            // Hover directly on middle item (index 2)
            let mid_bg = layout.items[2].icon_bg_rect;
            let hx = mid_bg.x as f64 + mid_bg.width as f64 * 0.5;
            let hy = mid_bg.y as f64 + mid_bg.height as f64 * 0.5;
            let action = anim.on_pointer_motion(&cfg, &layout, hx, hy);
            assert!(action.needs_redraw);

            for _ in 0..40 {
                anim.step(&cfg, &layout, 1.0 / 120.0);
            }

            let item2 = anim.animated_items()[2];
            assert!(item2.scale > 1.5, "expected high magnification for {pos:?}");
            assert!(item2.lift > 15.0, "expected cross-axis lift for {pos:?}");

            let rest2 = layout.items[2].icon_bg_rect;
            match pos {
                Position::Bottom => {
                    assert!(item2.icon_bg_rect.y < rest2.y as f32);
                    assert_eq!(item2.dot_offset.1, 0.0);
                }
                Position::Top => {
                    assert!(item2.icon_bg_rect.y > rest2.y as f32);
                    assert_eq!(item2.dot_offset.1, 0.0);
                }
                Position::Left => {
                    assert!(item2.icon_bg_rect.x > rest2.x as f32);
                    assert_eq!(item2.dot_offset.0, 0.0);
                }
                Position::Right => {
                    assert!(item2.icon_bg_rect.x < rest2.x as f32);
                    assert_eq!(item2.dot_offset.0, 0.0);
                }
            }
        }
    }

    #[test]
    fn pre_ghosting_guard_and_lifted_hit_testing() {
        let cfg = snappy_cfg(Position::Bottom);
        let layout = DockLayout::compute(&cfg, sample_items(), None);
        let mut anim = SnappyAnimator::with_capacity(layout.items.len());
        anim.sync_layout(&cfg, &layout);

        // Moving inside transparent headroom while inactive must NOT trigger magnification.
        let mid_bg = layout.items[2].icon_bg_rect;
        let hx = mid_bg.x as f64 + mid_bg.width as f64 * 0.5;
        let headroom_y = (layout.pill_rect.y - 10) as f64;
        let ghost = anim.on_pointer_motion(&cfg, &layout, hx, headroom_y);
        assert!(!ghost.needs_redraw);
        assert!(!anim.is_magnifying());
        assert_eq!(anim.input_rect(), layout.pill_rect);

        // Enter the resting pill.
        let enter_y = mid_bg.y as f64 + mid_bg.height as f64 * 0.5;
        assert!(anim.on_pointer_motion(&cfg, &layout, hx, enter_y).needs_redraw);
        for _ in 0..40 {
            anim.step(&cfg, &layout, 1.0 / 120.0);
        }

        // Input rect expanded to cover lifted icon in headroom.
        assert!(anim.input_rect().y < layout.pill_rect.y);
        assert!(anim.input_rect().height > layout.pill_rect.height);

        // Moving pointer onto the lifted top edge of item 2 stays active and hits item 2!
        let lifted_top_y = anim.animated_items()[2].icon_bg_rect.y as f64 + 4.0;
        assert!(lifted_top_y < layout.pill_rect.y as f64);
        assert!(
            anim.on_pointer_motion(&cfg, &layout, hx, lifted_top_y)
                .needs_redraw
        );
        assert!(anim.is_magnifying());
        let hit = anim.hit_test(&layout, hx, lifted_top_y);
        assert_eq!(
            hit,
            Some(HitResult {
                item_index: 2,
                kind: HitKind::App
            })
        );
    }

    #[test]
    fn contract_delay_holds_then_contracts_and_collapses_input_rect() {
        let mut cfg = snappy_cfg(Position::Bottom);
        cfg.contract_delay = 250;
        let layout = DockLayout::compute(&cfg, sample_items(), None);
        let mut anim = SnappyAnimator::with_capacity(layout.items.len());
        anim.sync_layout(&cfg, &layout);

        let mid_bg = layout.items[2].icon_bg_rect;
        let hx = mid_bg.x as f64 + mid_bg.width as f64 * 0.5;
        let hy = mid_bg.y as f64 + mid_bg.height as f64 * 0.5;
        anim.on_pointer_motion(&cfg, &layout, hx, hy);
        for _ in 0..40 {
            anim.step(&cfg, &layout, 1.0 / 120.0);
        }

        // Pointer leaves -> arm ContractDelay timer, keep expanded.
        let leave_act = anim.on_pointer_leave(&cfg);
        assert_eq!(leave_act.schedule_contract_ms, Some(250));
        assert!(!leave_act.needs_redraw);

        // Re-entry cancels contract timer.
        let reenter = anim.on_pointer_motion(&cfg, &layout, hx, hy);
        assert!(reenter.cancel_contract);
        assert!(!anim.on_contract_timeout());

        // Leave again and fire timeout.
        assert_eq!(
            anim.on_pointer_leave(&cfg).schedule_contract_ms,
            Some(250)
        );
        assert!(anim.on_contract_timeout());

        // Step until all springs settle back to rest.
        let mut settled = false;
        for _ in 0..400 {
            if !anim.step(&cfg, &layout, 1.0 / 120.0) {
                settled = true;
                break;
            }
        }
        assert!(settled);
        assert!(anim.is_at_rest());
        assert_eq!(anim.input_rect(), layout.pill_rect);
    }

    #[test]
    fn zero_heap_allocations_across_hover_sweep_frames() {
        let cfg = snappy_cfg(Position::Bottom);
        let layout = DockLayout::compute(&cfg, sample_items(), None);
        let mut anim = SnappyAnimator::with_capacity(layout.items.len());
        anim.sync_layout(&cfg, &layout);

        let scale_ptr = anim.scale_springs.as_ptr();
        let disp_ptr = anim.disp_springs.as_ptr();
        let items_ptr = anim.animated_items.as_ptr();
        let z_ptr = anim.z_order.as_ptr();
        let mag_scales_ptr = anim.mag_layout.scales.as_ptr();
        let mag_disp_ptr = anim.mag_layout.displacements.as_ptr();
        let mag_centers_ptr = anim.mag_layout.centers.as_ptr();

        let pill = layout.pill_rect;
        let hy = pill.y as f64 + pill.height as f64 * 0.4;
        for frame in 0..200 {
            let hx = pill.x as f64 + ((frame as f64 / 199.0) * pill.width as f64);
            let _ = anim.on_pointer_motion(&cfg, &layout, hx, hy);
            let _ = anim.step(&cfg, &layout, 1.0 / 120.0);
        }

        assert_eq!(anim.scale_springs.as_ptr(), scale_ptr);
        assert_eq!(anim.disp_springs.as_ptr(), disp_ptr);
        assert_eq!(anim.animated_items.as_ptr(), items_ptr);
        assert_eq!(anim.z_order.as_ptr(), z_ptr);
        assert_eq!(anim.mag_layout.scales.as_ptr(), mag_scales_ptr);
        assert_eq!(anim.mag_layout.displacements.as_ptr(), mag_disp_ptr);
        assert_eq!(anim.mag_layout.centers.as_ptr(), mag_centers_ptr);
    }

    #[test]
    fn freeze_for_menu_holds_item_scale_above_threshold_and_ignores_pointer_leave() {
        let cfg = snappy_cfg(Position::Bottom);
        let layout = DockLayout::compute(&cfg, sample_items(), None);
        let mut anim = SnappyAnimator::with_capacity(layout.items.len());
        anim.sync_layout(&cfg, &layout);

        anim.freeze_for_menu(&cfg, 1);
        assert!(anim.is_frozen());
        // Leave/motion must be ignored and springs stay frozen until unfreeze_menu.
        assert_eq!(anim.on_pointer_leave(&cfg), PointerAction::default());
        assert!(!anim.step(&cfg, &layout, 1.0 / 60.0));
        assert!(anim.animated_items()[1].scale >= 1.15 - 1e-5);
        assert!(anim.animated_icon_bg_rect(&layout, 1).is_some());

        assert!(anim.unfreeze_menu());
        assert!(!anim.is_frozen());
        assert!(!anim.unfreeze_menu());
        assert!(anim.step(&cfg, &layout, 1.0 / 60.0));
    }
}
