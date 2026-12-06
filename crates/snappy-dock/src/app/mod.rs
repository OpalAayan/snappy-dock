//! Application state glue (`DockApp`) implementing [`DockView`] for the Wayland dock.

mod menu_bridge;
mod pointer;

use std::collections::HashMap;
use std::path::PathBuf;

use snappy_core::config::{AutoHideMode, DockConfig};
use snappy_core::state::{DockItem, DockState, Rect};
use snappy_core::wm_types::WmEvent;
use snappy_icons::IconCache;
use snappy_wm::{HyprlandBackend, WmBackend, WmError};

use snappy_dock::autohide::AutoHideController;
use snappy_dock::layout::{DisplayItem, DockLayout, build_display_items, compute_global_dock_rect};
use snappy_dock::menu::{ContextMenuState, MenuLayout};
use snappy_dock::snappy::{PointerAction, SnappyAnimator};
use snappy_dock::text::TextEngine;
use snappy_dock::wayland::{
    DockView, MenuClickOutcome, MenuSyncOutcome, RightClickOutcome, SurfaceMetrics,
};

/// Loads `config.ini` if present and logs any parse warnings cleanly.
pub fn load_config_with_warnings(path: Option<&PathBuf>) -> DockConfig {
    let Some(path) = path else {
        return DockConfig::default();
    };
    let res = DockConfig::load_from_path(path);
    for w in &res.warnings {
        tracing::warn!("{w}");
    }
    res.config
}

pub(super) struct OutputViewState {
    pub layout: Option<DockLayout>,
    pub configured_size: Option<(u32, u32)>,
    pub animator: SnappyAnimator,
    pub autohide: AutoHideController,
    pub hovered_index: Option<usize>,
    pub effective_scale: f64,
}

impl OutputViewState {
    pub fn new(item_capacity: usize, autohide_mode: AutoHideMode) -> Self {
        Self {
            layout: None,
            configured_size: None,
            animator: SnappyAnimator::with_capacity(item_capacity.max(16)),
            autohide: AutoHideController::new(autohide_mode),
            hovered_index: None,
            effective_scale: 1.0,
        }
    }
}

pub(super) fn leave_hide_delay_ms(cfg: &DockConfig) -> u32 {
    if cfg.autohide_mode.is_enabled() {
        cfg.hotspot_delay
    } else {
        0
    }
}

/// Top-level application state bridging `HyprlandBackend`, `DockState`, `IconCache`,
/// per-output Snappy/AutoHide controllers, tooltips, and context menus.
pub struct DockApp {
    pub cfg: DockConfig,
    pub config_path: Option<PathBuf>,
    pub pinned_path: Option<PathBuf>,
    pub state: DockState,
    pub display_items: Vec<DisplayItem>,
    pub backend: HyprlandBackend,
    pub icon_cache: IconCache,
    pub(super) text_engine: Option<TextEngine>,
    pub(super) active_menu: Option<(ContextMenuState, MenuLayout)>,
    pub(super) outputs: HashMap<String, OutputViewState>,
}

impl DockApp {
    pub fn new(
        cfg: DockConfig,
        config_path: Option<PathBuf>,
        pinned_path: Option<PathBuf>,
        state: DockState,
        backend: HyprlandBackend,
    ) -> Self {
        let display_items = build_display_items(&cfg, &state);
        let icon_cache = IconCache::from_config(&cfg);
        Self {
            cfg,
            config_path,
            pinned_path,
            state,
            display_items,
            backend,
            icon_cache,
            text_engine: None,
            active_menu: None,
            outputs: HashMap::new(),
        }
    }

    pub(super) fn find_app_for_class(&self, class_name: &str) -> Option<DockItem> {
        self.display_items.iter().find_map(|item| match item {
            DisplayItem::App(app) if app.class_name.eq_ignore_ascii_case(class_name) => {
                Some(app.clone())
            }
            _ => None,
        })
    }

    pub(super) fn anchor_rect_for_class(
        &self,
        output_name: &str,
        class_name: &str,
        fallback_idx: usize,
    ) -> Rect {
        let item_idx = self
            .display_items
            .iter()
            .position(|item| match item {
                DisplayItem::App(app) => app.class_name.eq_ignore_ascii_case(class_name),
                DisplayItem::Launcher => false,
            })
            .unwrap_or(fallback_idx);

        if let Some(entry) = self.outputs.get(output_name)
            && let Some(ref layout) = entry.layout
            && let Some(it) = layout.items.get(item_idx)
        {
            return it.icon_bg_rect;
        }
        Rect::new(0, 0, 1, 1)
    }

    pub(super) fn save_pinned(&self) {
        if let Some(ref p_path) = self.pinned_path
            && let Err(err) = self.state.save_pinned_to_path(p_path)
        {
            tracing::warn!("Failed to save pinned apps to {}: {err}", p_path.display());
        }
    }

    pub fn toggle_all_visibility(&mut self, output_names: &[String]) -> Vec<(String, PointerAction)> {
        let mut actions = Vec::new();
        for name in output_names {
            let configured_size = self.outputs.get(name).and_then(|o| o.configured_size);
            let entry = self.ensure_output_state(name, configured_size);
            let react = entry.autohide.toggle_visibility();
            let action = PointerAction::default().merge(react);
            if action != PointerAction::default() {
                actions.push((name.clone(), action));
            }
        }
        actions
    }

    pub(super) fn ensure_output_state(
        &mut self,
        output_name: &str,
        configured_size: Option<(u32, u32)>,
    ) -> &mut OutputViewState {
        let item_len = self.display_items.len();
        let autohide_mode = self.cfg.autohide_mode;
        let entry = self
            .outputs
            .entry(output_name.to_string())
            .or_insert_with(|| OutputViewState::new(item_len, autohide_mode));

        if entry.layout.is_none() || entry.configured_size != configured_size {
            let layout =
                DockLayout::compute(&self.cfg, self.display_items.clone(), configured_size);
            entry.animator.sync_layout(&self.cfg, &layout);
            entry.configured_size = configured_size;
            entry.layout = Some(layout);
        }

        entry
    }

    pub(super) fn compute_output_overlap(&self, output_name: &str) -> bool {
        let Some(monitor) = self.state.monitors.iter().find(|m| m.name == output_name) else {
            return false;
        };
        let mon_rect = monitor.logical_rect();
        let computed;
        let layout = match self
            .outputs
            .get(output_name)
            .and_then(|o| o.layout.as_ref())
        {
            Some(l) => l,
            None => {
                computed = DockLayout::compute(&self.cfg, self.display_items.clone(), None);
                &computed
            }
        };
        let dock_rect = compute_global_dock_rect(&self.cfg, layout, mon_rect);
        self.state
            .any_window_overlaps(output_name, monitor.active_workspace_id, &dock_rect)
    }

    pub fn has_any_floating_on_active_workspaces(&self) -> bool {
        if self.cfg.autohide_mode != AutoHideMode::Dodge {
            return false;
        }
        self.state.monitors.iter().any(|m| {
            self.state
                .has_floating_window_on_workspace(&m.name, m.active_workspace_id)
        })
    }

    pub fn refresh_dodge_overlaps(
        &mut self,
        output_names: &[String],
    ) -> Vec<(String, PointerAction)> {
        if self.cfg.autohide_mode != AutoHideMode::Dodge {
            return Vec::new();
        }
        let mut actions = Vec::new();
        for output_name in output_names {
            let overlapping = self.compute_output_overlap(output_name);
            let configured_size = self.outputs.get(output_name).and_then(|o| o.configured_size);
            self.ensure_output_state(output_name, configured_size);
            let cfg = &self.cfg;
            if let Some(entry) = self.outputs.get_mut(output_name) {
                let react = entry.autohide.set_overlapping(overlapping);
                let mut action = PointerAction::default().merge(react);
                if entry.autohide.target_hidden() {
                    let leave = entry.animator.on_pointer_leave(cfg);
                    action.needs_redraw |= leave.needs_redraw;
                    if entry.hovered_index.take().is_some() {
                        action.needs_redraw = true;
                    }
                }
                if action != PointerAction::default() {
                    actions.push((output_name.clone(), action));
                }
            }
        }
        actions
    }

    pub fn sync_all_autohide_modes(
        &mut self,
        output_names: &[String],
    ) -> Vec<(String, PointerAction)> {
        let hide_delay = leave_hide_delay_ms(&self.cfg);
        let new_mode = self.cfg.autohide_mode;
        let mut actions = Vec::new();

        for output_name in output_names {
            let overlapping = if new_mode == AutoHideMode::Dodge {
                self.compute_output_overlap(output_name)
            } else {
                false
            };
            let configured_size = self.outputs.get(output_name).and_then(|o| o.configured_size);
            let entry = self.ensure_output_state(output_name, configured_size);
            let mode_react = entry.autohide.set_mode(new_mode, hide_delay);
            let overlap_react = if new_mode == AutoHideMode::Dodge {
                entry.autohide.set_overlapping(overlapping)
            } else {
                Default::default()
            };
            let mut action = PointerAction::default().merge(mode_react).merge(overlap_react);
            if entry.autohide.target_hidden() && entry.hovered_index.take().is_some() {
                action.needs_redraw = true;
            }
            if action != PointerAction::default() {
                actions.push((output_name.clone(), action));
            }
        }
        actions
    }

    pub fn rebuild_items(&mut self, reset_animators: bool) {
        self.display_items = build_display_items(&self.cfg, &self.state);
        for (output, out_state) in &mut self.outputs {
            let layout = DockLayout::compute(
                &self.cfg,
                self.display_items.clone(),
                out_state.configured_size,
            );
            if reset_animators {
                out_state.animator.reset(&self.cfg, &layout);
                out_state.hovered_index = None;
            } else {
                out_state.animator.sync_layout(&self.cfg, &layout);
                if let Some(idx) = out_state.hovered_index
                    && idx >= self.display_items.len()
                {
                    tracing::trace!(output, idx, "Clearing out-of-bounds hover index");
                    out_state.hovered_index = None;
                }
            }
            out_state.layout = Some(layout);
        }
    }

    pub fn handle_hypr_events(&mut self) -> Result<bool, WmError> {
        let events = self.backend.read_events()?;
        let mut needs_resync = false;
        let mut changed = false;

        let dodge_active = self.cfg.autohide_mode == AutoHideMode::Dodge;
        for ev in &events {
            tracing::debug!(?ev, "Received WM event");
            match ev {
                WmEvent::NeedsResync => needs_resync = true,
                // In Dodge mode, closing/moving/toggling windows can cause Hyprland to retile
                // sibling windows without emitting geometry over Socket2.
                WmEvent::WindowClosed { .. }
                | WmEvent::WindowMovedWorkspace { .. }
                | WmEvent::WindowFloatingChanged { .. } => {
                    if self.state.apply_event(ev) {
                        changed = true;
                    }
                    if dodge_active {
                        needs_resync = true;
                    }
                }
                _ => {
                    if self.state.apply_event(ev) {
                        changed = true;
                    }
                }
            }
        }

        if needs_resync {
            match self.backend.snapshot() {
                Ok(snap) => {
                    if self.state.apply_snapshot(snap) {
                        changed = true;
                    }
                }
                Err(err) => tracing::warn!("Snapshot resync failed: {err}"),
            }
        }

        if changed {
            self.rebuild_items(false);
        }

        Ok(changed)
    }

    pub fn reconnect_and_resync(&mut self) -> Result<bool, WmError> {
        self.backend.reconnect_events()?;
        let snap = self.backend.snapshot()?;
        let changed = self.state.apply_snapshot(snap);
        if changed {
            self.rebuild_items(false);
        }
        Ok(changed)
    }
}

impl DockView for DockApp {
    fn config(&self) -> &DockConfig {
        &self.cfg
    }

    fn surface_metrics(
        &self,
        output_name: &str,
        configured_size: Option<(u32, u32)>,
    ) -> SurfaceMetrics {
        self.compute_surface_metrics(output_name, configured_size)
    }

    fn step_animation(
        &mut self,
        output_name: &str,
        configured_size: Option<(u32, u32)>,
        dt_secs: f64,
    ) -> bool {
        self.step_output_animation(output_name, configured_size, dt_secs)
    }

    fn render_surface(
        &mut self,
        output_name: &str,
        configured_size: Option<(u32, u32)>,
        scale: f64,
        buf: &mut [u8],
        width_px: u32,
        height_px: u32,
    ) {
        self.render_output_surface(output_name, configured_size, scale, buf, width_px, height_px);
    }

    fn on_pointer_motion(
        &mut self,
        output_name: &str,
        configured_size: Option<(u32, u32)>,
        x: f64,
        y: f64,
    ) -> PointerAction {
        self.handle_pointer_motion(output_name, configured_size, x, y)
    }

    fn on_pointer_leave(
        &mut self,
        output_name: &str,
        configured_size: Option<(u32, u32)>,
    ) -> PointerAction {
        self.handle_pointer_leave(output_name, configured_size)
    }

    fn on_hide_timeout(
        &mut self,
        output_name: &str,
        configured_size: Option<(u32, u32)>,
    ) -> PointerAction {
        self.handle_hide_timeout(output_name, configured_size)
    }

    fn on_output_added(&mut self, output_name: &str) -> PointerAction {
        self.handle_output_added(output_name)
    }

    fn on_output_removed(&mut self, output_name: &str) {
        self.handle_output_removed(output_name);
    }

    fn on_pointer_left_click(
        &mut self,
        output_name: &str,
        configured_size: Option<(u32, u32)>,
        x: f64,
        y: f64,
    ) {
        self.handle_pointer_left_click(output_name, configured_size, x, y);
    }

    fn on_output_scale_changed(&mut self, output_name: &str, scale: f64) {
        self.handle_output_scale_changed(output_name, scale);
    }

    fn hovered_tooltip_target(&mut self, output_name: &str) -> Option<(usize, snappy_dock::wayland::PopupLaunch)> {
        self.compute_hovered_tooltip_target(output_name)
    }

    fn render_tooltip_popup(
        &mut self,
        output_name: &str,
        scale: f64,
        buf: &mut [u8],
        width_px: u32,
        height_px: u32,
    ) {
        self.render_tooltip_for_output(output_name, scale, buf, width_px, height_px);
    }

    fn on_pointer_right_click(
        &mut self,
        output_name: &str,
        configured_size: Option<(u32, u32)>,
        x: f64,
        y: f64,
    ) -> RightClickOutcome {
        self.handle_pointer_right_click(output_name, configured_size, x, y)
    }

    fn close_context_menu(&mut self) -> Option<(String, PointerAction)> {
        self.close_menu_and_unlock()
    }

    fn close_all_context_menus(&mut self) -> Vec<(String, PointerAction)> {
        self.unlock_all_menus()
    }

    fn sync_context_menu(&mut self) -> MenuSyncOutcome {
        self.sync_open_context_menu()
    }

    fn on_menu_pointer_motion(&mut self, x: f64, y: f64) -> bool {
        self.handle_menu_pointer_motion(x, y)
    }

    fn on_menu_pointer_leave(&mut self) -> bool {
        self.handle_menu_pointer_leave()
    }

    fn on_menu_scroll(&mut self, delta_y: f64) -> bool {
        self.handle_menu_scroll(delta_y)
    }

    fn on_menu_left_click(&mut self, x: f64, y: f64) -> MenuClickOutcome {
        self.handle_menu_left_click(x, y)
    }

    fn render_menu_popup(
        &mut self,
        scale: f64,
        buf: &mut [u8],
        width_px: u32,
        height_px: u32,
    ) {
        self.render_open_menu_popup(scale, buf, width_px, height_px);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use snappy_core::config::{DockMode, Position};
    use snappy_core::state::{MonitorInfo, WindowInfo};
    use std::fs;
    use std::os::unix::net::UnixListener;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempSockDir {
        path: PathBuf,
    }

    impl TempSockDir {
        fn new(label: &str) -> Self {
            let id = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "snappy-dock-app-test-{label}-{}-{id}",
                std::process::id()
            ));
            fs::create_dir_all(&path).expect("create temp test dir");
            Self { path }
        }
    }

    impl Drop for TempSockDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn test_app(cfg: DockConfig) -> (TempSockDir, UnixListener, DockApp) {
        let dir = TempSockDir::new("dockapp");
        let sock1 = dir.path.join(".socket.sock");
        let sock2 = dir.path.join(".socket2.sock");
        let listener = UnixListener::bind(&sock2).expect("bind mock socket2");
        let backend = HyprlandBackend::connect_with_paths(sock1, sock2).expect("mock backend");

        let mut state = DockState::new();
        state.pin("kitty", None);
        state.monitors.push(MonitorInfo {
            id: 0,
            name: "DP-1".to_string(),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            scale: 1.0,
            transform: 0,
            active_workspace_id: 1,
            focused: true,
        });
        state.windows.push(WindowInfo {
            id: "0x1".to_string(),
            class_name: "kitty".to_string(),
            title: "kitty".to_string(),
            icon: "kitty".to_string(),
            x: 0,
            y: 0,
            w: 1920,
            h: 1080,
            monitor: "DP-1".to_string(),
            workspace_id: 1,
            mapped: true,
            hidden: false,
            floating: false,
            fullscreen: false,
            active: true,
        });

        let app = DockApp::new(cfg, None, None, state, backend);
        (dir, listener, app)
    }

    #[test]
    fn on_output_removed_shrinks_outputs_and_clears_stale_menu() {
        let cfg = DockConfig {
            mode: DockMode::Snappy,
            ..DockConfig::default()
        };
        let (_dir, _listener, mut app) = test_app(cfg);

        let _ = app.on_output_added("DP-1");
        let _ = app.on_output_added("HDMI-A-1");
        assert_eq!(app.outputs.len(), 2);

        // Open a context menu on DP-1 (item index 1 = kitty).
        let center = {
            let r = app.outputs["DP-1"].layout.as_ref().expect("layout").items[1].icon_bg_rect;
            (r.x as f64 + r.width as f64 * 0.5, r.y as f64 + r.height as f64 * 0.5)
        };
        assert!(matches!(
            app.on_pointer_right_click("DP-1", None, center.0, center.1),
            RightClickOutcome::OpenMenu { .. }
        ));
        assert!(app.active_menu.is_some());

        // Hot-unplug DP-1 -> removes DP-1 from `outputs` and drops its stale menu.
        app.on_output_removed("DP-1");
        assert_eq!(app.outputs.len(), 1);
        assert!(!app.outputs.contains_key("DP-1"));
        assert!(app.outputs.contains_key("HDMI-A-1"));
        assert!(app.active_menu.is_none());

        app.on_output_removed("HDMI-A-1");
        assert!(app.outputs.is_empty());
    }

    #[test]
    fn closing_app_while_menu_open_unfreezes_animator_and_unlocks_autohide() {
        let cfg = DockConfig {
            mode: DockMode::Snappy,
            autohide_mode: AutoHideMode::Dodge,
            ..DockConfig::default()
        };
        let (_dir, _listener, mut app) = test_app(cfg);
        app.state.unpin("kitty");
        app.rebuild_items(false);
        let _ = app.on_output_added("DP-1");

        // Open context menu on unpinned running kitty (index 1).
        let center = {
            let r = app.outputs["DP-1"].layout.as_ref().expect("layout").items[1].icon_bg_rect;
            (r.x as f64 + r.width as f64 * 0.5, r.y as f64 + r.height as f64 * 0.5)
        };
        assert!(matches!(
            app.on_pointer_right_click("DP-1", None, center.0, center.1),
            RightClickOutcome::OpenMenu { .. }
        ));
        assert!(app.outputs["DP-1"].animator.is_frozen());
        assert!(app.outputs["DP-1"].autohide.is_menu_open());

        // App closes while menu is open -> sync_context_menu returns Close.
        app.state.windows.clear();
        app.rebuild_items(false);
        assert_eq!(app.sync_context_menu(), MenuSyncOutcome::Close);

        // `close_all_context_menus()` (called by WaylandDock::close_menu_popup) MUST
        // unfreeze SnappyAnimator and release AutoHide menu lock cleanly.
        let unlocked = app.close_all_context_menus();
        assert!(!unlocked.is_empty());
        assert!(!app.outputs["DP-1"].animator.is_frozen());
        assert!(!app.outputs["DP-1"].autohide.is_menu_open());
    }

    #[test]
    fn dodge_overlap_with_open_menu_stays_revealed_until_menu_closes() {
        let cfg = DockConfig {
            mode: DockMode::Snappy,
            autohide_mode: AutoHideMode::Dodge,
            hotspot_delay: 250,
            ..DockConfig::default()
        };
        let (_dir, _listener, mut app) = test_app(cfg);
        app.state.windows.clear();
        app.rebuild_items(false);
        let _ = app.on_output_added("DP-1");

        let center = {
            let r = app.outputs["DP-1"].layout.as_ref().expect("layout").items[1].icon_bg_rect;
            (r.x as f64 + r.width as f64 * 0.5, r.y as f64 + r.height as f64 * 0.5)
        };
        assert!(matches!(
            app.on_pointer_right_click("DP-1", None, center.0, center.1),
            RightClickOutcome::OpenMenu { .. }
        ));

        // Window appears overlapping dock while menu is open -> dock stays revealed!
        app.state.windows.push(WindowInfo {
            id: "0x9".to_string(),
            class_name: "foot".to_string(),
            x: 0,
            y: 0,
            w: 1920,
            h: 1080,
            monitor: "DP-1".to_string(),
            workspace_id: 1,
            mapped: true,
            active: true,
            ..WindowInfo::default()
        });
        app.rebuild_items(false);
        let outputs = vec!["DP-1".to_string()];
        let _ = app.refresh_dodge_overlaps(&outputs);
        assert!(!app.outputs["DP-1"].autohide.target_hidden());
        assert!(app.outputs["DP-1"].autohide.overlapping());

        // Pointer leaves dock while menu is open, then menu closes -> schedules hide, then hides!
        let _ = app.on_pointer_leave("DP-1", None);
        let actions = app.close_all_context_menus();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].1.schedule_hide_ms, Some(250));
        let timeout = app.on_hide_timeout("DP-1", None);
        assert!(timeout.needs_redraw);
        assert!(app.outputs["DP-1"].autohide.target_hidden());
    }

    #[test]
    fn live_config_switching_updates_mode_position_full_width_and_autohide() {
        let cfg = DockConfig {
            mode: DockMode::Snappy,
            position: Position::Bottom,
            full_width: false,
            autohide_mode: AutoHideMode::Dodge,
            ..DockConfig::default()
        };
        let (_dir, _listener, mut app) = test_app(cfg);
        let outputs = vec!["DP-1".to_string()];
        let _ = app.on_output_added("DP-1");
        let _ = app.refresh_dodge_overlaps(&outputs);
        assert!(app.outputs["DP-1"].autohide.target_hidden());

        // Switch live to Static + Top + FullWidth + AutoHideMode::Never.
        app.cfg.mode = DockMode::Static;
        app.cfg.position = Position::Top;
        app.cfg.full_width = true;
        app.cfg.autohide_mode = AutoHideMode::Never;
        app.rebuild_items(true);
        let actions = app.sync_all_autohide_modes(&outputs);
        assert!(actions.iter().any(|(_, a)| a.cancel_hide && a.needs_redraw));
        assert!(!app.outputs["DP-1"].autohide.target_hidden());
        assert!(!app.has_any_floating_on_active_workspaces());
        assert_eq!(
            app.outputs["DP-1"].layout.as_ref().expect("layout").headroom,
            0
        );
    }
}
