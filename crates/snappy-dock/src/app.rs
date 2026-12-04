//! Application state glue (`DockApp`) implementing [`DockView`] for the Wayland dock.

use std::collections::HashMap;
use std::path::PathBuf;

use snappy_core::config::{AutoHideMode, DockConfig, DockMode};
use snappy_core::state::{DockItem, DockState, Rect};
use snappy_core::wm_types::{WindowAction, WmEvent};
use snappy_icons::IconCache;
use snappy_wm::{HyprlandBackend, WmBackend, WmError};

use snappy_dock::autohide::AutoHideController;
use snappy_dock::layout::{DisplayItem, DockLayout, FRect, HitKind, build_display_items, compute_global_dock_rect};
use snappy_dock::render::{render_dock_animated, uses_default_launcher_dots};
use snappy_dock::snappy::{PointerAction, SnappyAnimator};
use snappy_dock::text::TextEngine;
use snappy_dock::wayland::{DockView, MenuClickOutcome, MenuSyncOutcome, PopupLaunch, RightClickOutcome, SurfaceMetrics};
use snappy_dock::menu::{
    ContextMenuState, MenuCommand, MenuLayout, measure_tooltip, render_context_menu,
    render_tooltip, tooltip_text_for_item,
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

struct OutputViewState {
    layout: Option<DockLayout>,
    configured_size: Option<(u32, u32)>,
    animator: SnappyAnimator,
    autohide: AutoHideController,
    hovered_index: Option<usize>,
    effective_scale: f64,
}

impl OutputViewState {
    fn new(item_capacity: usize, autohide_mode: AutoHideMode) -> Self {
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

fn leave_hide_delay_ms(cfg: &DockConfig) -> u32 {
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
    text_engine: Option<TextEngine>,
    active_menu: Option<(ContextMenuState, MenuLayout)>,
    outputs: HashMap<String, OutputViewState>,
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

    fn find_app_for_class(&self, class_name: &str) -> Option<DockItem> {
        self.display_items.iter().find_map(|item| match item {
            DisplayItem::App(app) if app.class_name.eq_ignore_ascii_case(class_name) => {
                Some(app.clone())
            }
            _ => None,
        })
    }

    fn anchor_rect_for_class(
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
        {
            if let Some(rect) = entry.animator.animated_icon_bg_rect(layout, item_idx) {
                return rect;
            }
            if let Some(it) = layout.items.get(item_idx) {
                return it.icon_bg_rect;
            }
        }
        Rect::new(0, 0, 1, 1)
    }

    fn save_pinned(&self) {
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

    fn ensure_output_state(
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

    fn compute_output_overlap(&self, output_name: &str) -> bool {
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
                    action.cancel_contract |= leave.cancel_contract;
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
        if let Some(out) = self.outputs.get(output_name)
            && out.configured_size == configured_size
            && let Some(ref layout) = out.layout
        {
            let input_rect = out.autohide.effective_input_rect(
                self.cfg.position,
                layout,
                out.animator.input_rect(),
            );
            return SurfaceMetrics {
                surface_width: layout.surface_width,
                surface_height: layout.surface_height,
                pill_rect: layout.pill_rect,
                input_rect,
                cross_axis_thickness: layout.cross_axis_thickness,
            };
        }

        let layout = DockLayout::compute(&self.cfg, self.display_items.clone(), configured_size);
        let input_rect = AutoHideController::new(self.cfg.autohide_mode).effective_input_rect(
            self.cfg.position,
            &layout,
            layout.pill_rect,
        );
        SurfaceMetrics {
            surface_width: layout.surface_width,
            surface_height: layout.surface_height,
            pill_rect: layout.pill_rect,
            input_rect,
            cross_axis_thickness: layout.cross_axis_thickness,
        }
    }

    fn step_animation(
        &mut self,
        output_name: &str,
        configured_size: Option<(u32, u32)>,
        dt_secs: f64,
    ) -> bool {
        let cfg = &self.cfg;
        let display_items = &self.display_items;
        let item_len = display_items.len();
        let entry = self
            .outputs
            .entry(output_name.to_string())
            .or_insert_with(|| OutputViewState::new(item_len, cfg.autohide_mode));

        if entry.layout.is_none() || entry.configured_size != configured_size {
            let layout = DockLayout::compute(cfg, display_items.clone(), configured_size);
            entry.animator.sync_layout(cfg, &layout);
            entry.configured_size = configured_size;
            entry.layout = Some(layout);
        }

        let snappy_active = if let Some(ref layout) = entry.layout {
            entry.animator.step(cfg, layout, dt_secs)
        } else {
            false
        };
        let hide_active = entry.autohide.step(dt_secs);
        snappy_active || hide_active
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
        self.ensure_output_state(output_name, configured_size);
        let need_text = !uses_default_launcher_dots(&self.cfg.launcher_icon)
            && self
                .display_items
                .iter()
                .any(|it| matches!(it, DisplayItem::Launcher));
        if need_text && self.text_engine.is_none() {
            self.text_engine = Some(TextEngine::new());
        }
        let Some(entry) = self.outputs.get(output_name) else {
            return;
        };
        let Some(ref layout) = entry.layout else {
            return;
        };

        let slide_offset = entry.autohide.slide_offset(self.cfg.position, layout);
        let skip_draw_hidden = entry.autohide.is_settled_hidden();
        render_dock_animated(
            &self.cfg,
            layout,
            &entry.animator,
            slide_offset,
            skip_draw_hidden,
            entry.hovered_index,
            &mut self.icon_cache,
            if need_text {
                self.text_engine.as_mut()
            } else {
                None
            },
            scale,
            buf,
            width_px,
            height_px,
        );
    }

    fn on_pointer_motion(
        &mut self,
        output_name: &str,
        configured_size: Option<(u32, u32)>,
        x: f64,
        y: f64,
    ) -> PointerAction {
        let cfg = &self.cfg;
        let display_items = &self.display_items;
        let item_len = display_items.len();
        let entry = self
            .outputs
            .entry(output_name.to_string())
            .or_insert_with(|| OutputViewState::new(item_len, cfg.autohide_mode));

        if entry.layout.is_none() || entry.configured_size != configured_size {
            let layout = DockLayout::compute(cfg, display_items.clone(), configured_size);
            entry.animator.sync_layout(cfg, &layout);
            entry.configured_size = configured_size;
            entry.layout = Some(layout);
        }

        let Some(ref layout) = entry.layout else {
            return PointerAction::default();
        };

        let hide_react = entry.autohide.on_pointer_enter();
        if !entry.autohide.allows_interaction() {
            let mut action = entry.animator.on_pointer_leave(cfg).merge(hide_react);
            if entry.hovered_index.take().is_some() {
                action.needs_redraw = true;
            }
            return action;
        }

        let mut action = entry.animator.on_pointer_motion(cfg, layout, x, y).merge(hide_react);
        let new_hover = entry.animator.hit_test(layout, x, y).map(|h| h.item_index);
        if new_hover != entry.hovered_index {
            entry.hovered_index = new_hover;
            action.needs_redraw = true;
        }
        action
    }

    fn on_pointer_leave(
        &mut self,
        output_name: &str,
        configured_size: Option<(u32, u32)>,
    ) -> PointerAction {
        let cfg = &self.cfg;
        let display_items = &self.display_items;
        let item_len = display_items.len();
        let entry = self
            .outputs
            .entry(output_name.to_string())
            .or_insert_with(|| OutputViewState::new(item_len, cfg.autohide_mode));

        if entry.layout.is_none() || entry.configured_size != configured_size {
            let layout = DockLayout::compute(cfg, display_items.clone(), configured_size);
            entry.animator.sync_layout(cfg, &layout);
            entry.configured_size = configured_size;
            entry.layout = Some(layout);
        }

        let hide_react = entry.autohide.on_pointer_leave(leave_hide_delay_ms(cfg));
        let mut action = entry.animator.on_pointer_leave(cfg).merge(hide_react);
        if entry.hovered_index.take().is_some() {
            action.needs_redraw = true;
        }
        action
    }

    fn on_contract_timeout(
        &mut self,
        output_name: &str,
        configured_size: Option<(u32, u32)>,
    ) -> PointerAction {
        let hide_delay = leave_hide_delay_ms(&self.cfg);
        let entry = self.ensure_output_state(output_name, configured_size);
        let snappy_redraw = entry.animator.on_contract_timeout();
        let hide_react = entry.autohide.on_contract_finished(hide_delay);
        PointerAction {
            needs_redraw: snappy_redraw,
            ..Default::default()
        }
        .merge(hide_react)
    }

    fn on_hide_timeout(
        &mut self,
        output_name: &str,
        configured_size: Option<(u32, u32)>,
    ) -> PointerAction {
        self.ensure_output_state(output_name, configured_size);
        let cfg = &self.cfg;
        let Some(entry) = self.outputs.get_mut(output_name) else {
            return PointerAction::default();
        };
        if entry.animator.is_contract_pending() {
            return PointerAction::default();
        }
        let react = entry.autohide.on_hide_timeout();
        let mut action = PointerAction::default().merge(react);
        if entry.autohide.target_hidden() {
            let leave = entry.animator.on_pointer_leave(cfg);
            action.needs_redraw |= leave.needs_redraw;
            action.cancel_contract |= leave.cancel_contract;
            if entry.hovered_index.take().is_some() {
                action.needs_redraw = true;
            }
        }
        action
    }

    fn on_output_added(&mut self, output_name: &str) -> PointerAction {
        if self.cfg.autohide_mode == AutoHideMode::Dodge {
            let overlapping = self.compute_output_overlap(output_name);
            let configured_size = self.outputs.get(output_name).and_then(|o| o.configured_size);
            let entry = self.ensure_output_state(output_name, configured_size);
            let react = entry.autohide.set_overlapping(overlapping);
            return PointerAction::default().merge(react);
        }
        let configured_size = self.outputs.get(output_name).and_then(|o| o.configured_size);
        let entry = self.ensure_output_state(output_name, configured_size);
        let react = entry.autohide.startup_reaction();
        PointerAction::default().merge(react)
    }

    fn on_pointer_left_click(
        &mut self,
        output_name: &str,
        configured_size: Option<(u32, u32)>,
        x: f64,
        y: f64,
    ) {
        self.ensure_output_state(output_name, configured_size);
        let action = {
            let Some(entry) = self.outputs.get(output_name) else {
                return;
            };
            if !entry.autohide.allows_interaction() {
                return;
            }
            let Some(ref layout) = entry.layout else {
                return;
            };
            let Some(hit) = entry.animator.hit_test(layout, x, y) else {
                return;
            };
            let Some(item_layout) = layout.items.get(hit.item_index) else {
                return;
            };

            match (hit.kind, &item_layout.item) {
                (HitKind::Launcher, DisplayItem::Launcher) => {
                    let cmd = self.cfg.launcher_cmd.trim();
                    if cmd.is_empty() {
                        tracing::warn!("Launcher clicked, but LauncherCmd is empty");
                        return;
                    }
                    WindowAction::LaunchCmd {
                        cmd: cmd.to_string(),
                    }
                }
                (HitKind::App, DisplayItem::App(app)) => {
                    if app.instances.is_empty() {
                        WindowAction::LaunchClass {
                            class_name: app.class_name.clone(),
                        }
                    } else if app.instances.len() == 1 {
                        WindowAction::Focus {
                            id: app.instances[0].id.clone(),
                        }
                    } else {
                        let next_idx = match app.instances.iter().position(|w| w.active) {
                            Some(active_idx) => (active_idx + 1) % app.instances.len(),
                            None => 0,
                        };
                        WindowAction::Focus {
                            id: app.instances[next_idx].id.clone(),
                        }
                    }
                }
                _ => return,
            }
        };

        tracing::debug!(?action, output = output_name, "Dispatching dock click");
        if let Err(err) = self.backend.dispatch(action) {
            tracing::warn!("Failed to dispatch dock click action: {err}");
        }
    }

    fn on_output_scale_changed(&mut self, output_name: &str, scale: f64) {
        let safe_scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        let item_len = self.display_items.len();
        let autohide_mode = self.cfg.autohide_mode;
        let entry = self
            .outputs
            .entry(output_name.to_string())
            .or_insert_with(|| OutputViewState::new(item_len, autohide_mode));
        let changed = (entry.effective_scale - safe_scale).abs() > 1e-4;
        entry.effective_scale = safe_scale;
        if changed {
            tracing::debug!(
                output = output_name,
                scale = safe_scale,
                "Output scale changed; clearing pixmap cache for re-rasterization"
            );
            self.icon_cache.clear_pixmaps();
        }
    }

    fn hovered_tooltip_target(&mut self, output_name: &str) -> Option<(usize, PopupLaunch)> {
        if self.active_menu.is_some() {
            return None;
        }
        let (idx, anchor_rect, text) = {
            let entry = self.outputs.get(output_name)?;
            if !entry.autohide.allows_interaction() {
                return None;
            }
            let layout = entry.layout.as_ref()?;
            let idx = entry.hovered_index?;
            let item = self.display_items.get(idx)?;
            let anchor_rect = entry.animator.animated_icon_bg_rect(layout, idx)?;
            let text = tooltip_text_for_item(item);
            (idx, anchor_rect, text)
        };
        let te = self.text_engine.get_or_insert_with(TextEngine::new);
        let logical_size = measure_tooltip(&self.cfg, &text, te);
        Some((
            idx,
            PopupLaunch {
                anchor_rect,
                logical_size,
            },
        ))
    }

    fn render_tooltip_popup(
        &mut self,
        output_name: &str,
        scale: f64,
        buf: &mut [u8],
        width_px: u32,
        height_px: u32,
    ) {
        let Some(item) = self
            .outputs
            .get(output_name)
            .and_then(|o| o.hovered_index)
            .and_then(|idx| self.display_items.get(idx))
        else {
            buf.fill(0);
            return;
        };
        let text = tooltip_text_for_item(item);
        let te = self.text_engine.get_or_insert_with(TextEngine::new);
        render_tooltip(&self.cfg, &text, te, scale, buf, width_px, height_px);
    }

    fn on_pointer_right_click(
        &mut self,
        output_name: &str,
        configured_size: Option<(u32, u32)>,
        x: f64,
        y: f64,
    ) -> RightClickOutcome {
        self.ensure_output_state(output_name, configured_size);
        let hit_app = {
            let Some(entry) = self.outputs.get(output_name) else {
                return RightClickOutcome::Ignore;
            };
            if !entry.autohide.allows_interaction() {
                return RightClickOutcome::Ignore;
            }
            let Some(ref layout) = entry.layout else {
                return RightClickOutcome::Ignore;
            };
            let Some(hit) = entry.animator.hit_test(layout, x, y) else {
                return RightClickOutcome::Ignore;
            };
            let Some(item_layout) = layout.items.get(hit.item_index) else {
                return RightClickOutcome::Ignore;
            };
            match (hit.kind, &item_layout.item) {
                (HitKind::App, DisplayItem::App(app)) => Some((hit.item_index, app.clone())),
                _ => None,
            }
        };

        let Some((item_index, app)) = hit_app else {
            if let Some((_, action)) = self.close_context_menu() {
                return RightClickOutcome::CloseMenu(action);
            }
            return RightClickOutcome::Ignore;
        };

        if let Some((ref cur, _)) = self.active_menu
            && cur.output_name == output_name
            && cur.class_name.eq_ignore_ascii_case(&app.class_name)
            && let Some((_, action)) = self.close_context_menu()
        {
            return RightClickOutcome::CloseMenu(action);
        }

        // Clear any pre-existing menu on another output before opening the new one.
        let _ = self.close_context_menu();

        let hide_delay = leave_hide_delay_ms(&self.cfg);
        let caps = self.backend.capabilities();
        let cfg = &self.cfg;
        let Some(entry) = self.outputs.get_mut(output_name) else {
            return RightClickOutcome::Ignore;
        };
        let Some(ref layout) = entry.layout else {
            return RightClickOutcome::Ignore;
        };

        entry.animator.freeze_for_menu(cfg, item_index);
        let _ = entry.animator.step(cfg, layout, 0.0);
        let anchor_rect = entry
            .animator
            .animated_icon_bg_rect(layout, item_index)
            .unwrap_or(layout.items[item_index].icon_bg_rect);
        let hide_react = entry.autohide.set_menu_open(true, hide_delay);

        let mut menu = ContextMenuState::new(output_name.to_string(), item_index, &app, cfg, caps);
        let menu_layout = menu.compute_layout(cfg, &app, caps);
        let launch = PopupLaunch {
            anchor_rect,
            logical_size: (menu_layout.width, menu_layout.height),
        };
        self.active_menu = Some((menu, menu_layout));

        let action = PointerAction {
            needs_redraw: true,
            cancel_contract: true,
            ..Default::default()
        }
        .merge(hide_react);

        RightClickOutcome::OpenMenu { launch, action }
    }

    fn close_context_menu(&mut self) -> Option<(String, PointerAction)> {
        let (menu, _) = self.active_menu.take()?;
        let hide_delay = leave_hide_delay_ms(&self.cfg);
        let entry = self.outputs.get_mut(&menu.output_name)?;
        let unfroze = entry.animator.unfreeze_menu();
        let hide_react = entry.autohide.set_menu_open(false, hide_delay);
        entry.hovered_index = None;
        let action = PointerAction {
            needs_redraw: unfroze || self.cfg.mode == DockMode::Snappy,
            ..Default::default()
        }
        .merge(hide_react);
        Some((menu.output_name, action))
    }

    fn sync_context_menu(&mut self) -> MenuSyncOutcome {
        let caps = self.backend.capabilities();
        let Some((mut menu, _)) = self.active_menu.take() else {
            return MenuSyncOutcome::Unchanged;
        };
        let app = self.find_app_for_class(&menu.class_name);
        if !menu.sync_with_app(&self.cfg, app.as_ref(), caps) {
            return MenuSyncOutcome::Close;
        }
        let Some(ref app) = app else {
            return MenuSyncOutcome::Close;
        };
        let layout = menu.compute_layout(&self.cfg, app, caps);
        let anchor_rect =
            self.anchor_rect_for_class(&menu.output_name, &menu.class_name, menu.item_index);
        let launch = PopupLaunch {
            anchor_rect,
            logical_size: (layout.width, layout.height),
        };
        self.active_menu = Some((menu, layout));
        MenuSyncOutcome::Redraw(launch)
    }

    fn on_menu_pointer_motion(&mut self, x: f64, y: f64) -> bool {
        let Some((ref mut menu, ref layout)) = self.active_menu else {
            return false;
        };
        menu.on_pointer_motion(layout, x, y)
    }

    fn on_menu_pointer_leave(&mut self) -> bool {
        let Some((ref mut menu, _)) = self.active_menu else {
            return false;
        };
        menu.on_pointer_leave()
    }

    fn on_menu_scroll(&mut self, delta_y: f64) -> bool {
        let caps = self.backend.capabilities();
        let Some((ref mut menu, ref mut layout)) = self.active_menu else {
            return false;
        };
        let Some(app) = self.display_items.iter().find_map(|item| match item {
            DisplayItem::App(app) if app.class_name.eq_ignore_ascii_case(&menu.class_name) => {
                Some(app)
            }
            _ => None,
        }) else {
            return false;
        };
        if menu.on_scroll(&self.cfg, app, caps, delta_y) {
            *layout = menu.compute_layout(&self.cfg, app, caps);
            true
        } else {
            false
        }
    }

    fn on_menu_left_click(&mut self, x: f64, y: f64) -> MenuClickOutcome {
        let caps = self.backend.capabilities();
        let Some((mut menu, _)) = self.active_menu.take() else {
            return MenuClickOutcome::None;
        };
        let Some(app) = self.find_app_for_class(&menu.class_name) else {
            self.active_menu = Some((
                menu,
                MenuLayout {
                    width: 1,
                    height: 1,
                    header_rect: FRect::new(0.0, 0.0, 0.0, 0.0),
                    header_sep_rect: FRect::new(0.0, 0.0, 0.0, 0.0),
                    rows: Vec::new(),
                    separators: Vec::new(),
                    ws_viewport: None,
                    ws_content_height: 0.0,
                    ws_max_scroll: 0.0,
                    scrollbar: None,
                },
            ));
            return MenuClickOutcome::Close { redraw_all: false };
        };

        let mut menu_layout = menu.compute_layout(&self.cfg, &app, caps);
        let cmd = menu.on_click(&self.cfg, &app, caps, x, y);

        match cmd {
            MenuCommand::None => {
                self.active_menu = Some((menu, menu_layout));
                MenuClickOutcome::None
            }
            MenuCommand::Navigate => {
                menu_layout = menu.compute_layout(&self.cfg, &app, caps);
                let anchor_rect = self.anchor_rect_for_class(
                    &menu.output_name,
                    &menu.class_name,
                    menu.item_index,
                );
                let launch = PopupLaunch {
                    anchor_rect,
                    logical_size: (menu_layout.width, menu_layout.height),
                };
                self.active_menu = Some((menu, menu_layout));
                MenuClickOutcome::Redraw(launch)
            }
            MenuCommand::DispatchAndClose(action) => {
                tracing::debug!(?action, "Dispatching context menu action");
                if let Err(err) = self.backend.dispatch(action) {
                    tracing::warn!("Failed to dispatch menu action: {err}");
                }
                self.active_menu = Some((menu, menu_layout));
                MenuClickOutcome::Close { redraw_all: false }
            }
            MenuCommand::PinAndClose { class_name, icon } => {
                if self.state.pin(&class_name, Some(&icon)) {
                    self.save_pinned();
                    self.rebuild_items(false);
                }
                self.active_menu = Some((menu, menu_layout));
                MenuClickOutcome::Close { redraw_all: true }
            }
            MenuCommand::UnpinAndClose { class_name } => {
                if self.state.unpin(&class_name) {
                    self.save_pinned();
                    self.rebuild_items(false);
                }
                self.active_menu = Some((menu, menu_layout));
                MenuClickOutcome::Close { redraw_all: true }
            }
            MenuCommand::Close => {
                self.active_menu = Some((menu, menu_layout));
                MenuClickOutcome::Close { redraw_all: false }
            }
        }
    }

    fn render_menu_popup(
        &mut self,
        scale: f64,
        buf: &mut [u8],
        width_px: u32,
        height_px: u32,
    ) {
        let Some((ref menu, ref layout)) = self.active_menu else {
            buf.fill(0);
            return;
        };
        let Some(app) = self.display_items.iter().find_map(|item| match item {
            DisplayItem::App(app) if app.class_name.eq_ignore_ascii_case(&menu.class_name) => {
                Some(app)
            }
            _ => None,
        }) else {
            buf.fill(0);
            return;
        };
        let te = self.text_engine.get_or_insert_with(TextEngine::new);
        render_context_menu(
            &self.cfg,
            menu,
            layout,
            app,
            &mut self.icon_cache,
            te,
            scale,
            buf,
            width_px,
            height_px,
        );
    }
}
