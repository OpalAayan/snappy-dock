//! Pointer, surface lifecycle, animation step, and dock rendering bridge for [`DockApp`].

use snappy_core::config::AutoHideMode;
use snappy_core::wm_types::WindowAction;
use snappy_dock::autohide::AutoHideController;
use snappy_dock::layout::{DisplayItem, DockLayout, HitKind};
use snappy_dock::render::render_dock_animated;
use snappy_dock::snappy::PointerAction;
use snappy_dock::wayland::SurfaceMetrics;
use snappy_wm::WmBackend;

use super::{DockApp, OutputViewState, leave_hide_delay_ms};

impl DockApp {
    pub(super) fn compute_surface_metrics(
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

    pub(super) fn step_output_animation(
        &mut self,
        output_name: &str,
        configured_size: Option<(u32, u32)>,
        dt_secs: f64,
    ) -> bool {
        self.ensure_output_state(output_name, configured_size);
        let cfg = &self.cfg;
        let Some(entry) = self.outputs.get_mut(output_name) else {
            return false;
        };
        let was_interactive = entry.autohide.allows_interaction();
        let hide_active = entry.autohide.step(dt_secs);
        let now_interactive = entry.autohide.allows_interaction();

        let mut snappy_woke = false;
        if !was_interactive
            && now_interactive
            && let Some((px, py)) = entry.last_pointer_pos
            && let Some(ref layout) = entry.layout
        {
            let wake = entry.animator.on_pointer_motion(cfg, layout, px, py);
            entry.hovered_index = entry
                .animator
                .hit_test(layout, px, py)
                .map(|h| h.item_index);
            snappy_woke = wake.needs_redraw || entry.hovered_index.is_some();
        }

        let snappy_active = if let Some(ref layout) = entry.layout {
            entry.animator.step(cfg, layout, dt_secs)
        } else {
            false
        };
        snappy_active || hide_active || snappy_woke
    }

    pub(super) fn render_output_surface(
        &mut self,
        output_name: &str,
        configured_size: Option<(u32, u32)>,
        scale: f64,
        buf: &mut [u8],
        width_px: u32,
        height_px: u32,
    ) {
        self.ensure_output_state(output_name, configured_size);
        let need_text = self.needs_text_for_dock();
        if need_text {
            let _ = self.text_engine_ready();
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

    pub(super) fn handle_pointer_motion(
        &mut self,
        output_name: &str,
        configured_size: Option<(u32, u32)>,
        x: f64,
        y: f64,
    ) -> PointerAction {
        self.ensure_output_state(output_name, configured_size);
        let cfg = &self.cfg;
        let Some(entry) = self.outputs.get_mut(output_name) else {
            return PointerAction::default();
        };
        let Some(ref layout) = entry.layout else {
            return PointerAction::default();
        };

        let hide_react = entry.autohide.on_pointer_enter();
        entry.last_pointer_pos = Some((x, y));
        if !entry.autohide.allows_interaction() {
            let mut action = entry.animator.on_pointer_leave(cfg).merge(hide_react);
            if entry.hovered_index.take().is_some() {
                action.needs_redraw = true;
            }
            return action;
        }

        let mut action = entry
            .animator
            .on_pointer_motion(cfg, layout, x, y)
            .merge(hide_react);
        let new_hover = entry.animator.hit_test(layout, x, y).map(|h| h.item_index);
        if new_hover != entry.hovered_index {
            entry.hovered_index = new_hover;
            action.needs_redraw = true;
        }
        action
    }

    pub(super) fn handle_pointer_leave(
        &mut self,
        output_name: &str,
        configured_size: Option<(u32, u32)>,
    ) -> PointerAction {
        let hide_delay = leave_hide_delay_ms(&self.cfg);
        self.ensure_output_state(output_name, configured_size);
        let cfg = &self.cfg;
        let Some(entry) = self.outputs.get_mut(output_name) else {
            return PointerAction::default();
        };
        let hide_react = entry.autohide.on_pointer_leave(hide_delay);
        entry.last_pointer_pos = None;
        let mut action = entry.animator.on_pointer_leave(cfg).merge(hide_react);
        if entry.hovered_index.take().is_some() {
            action.needs_redraw = true;
        }
        action
    }

    pub(super) fn handle_hide_timeout(
        &mut self,
        output_name: &str,
        configured_size: Option<(u32, u32)>,
    ) -> PointerAction {
        self.ensure_output_state(output_name, configured_size);
        let cfg = &self.cfg;
        let Some(entry) = self.outputs.get_mut(output_name) else {
            return PointerAction::default();
        };
        let react = entry.autohide.on_hide_timeout();
        let mut action = PointerAction::default().merge(react);
        if entry.autohide.target_hidden() {
            let leave = entry.animator.on_pointer_leave(cfg);
            action.needs_redraw |= leave.needs_redraw;
            if entry.hovered_index.take().is_some() {
                action.needs_redraw = true;
            }
        }
        action
    }

    pub(super) fn handle_output_added(&mut self, output_name: &str) -> PointerAction {
        if self.cfg.autohide_mode == AutoHideMode::Dodge {
            let overlapping = self.compute_output_overlap(output_name);
            let configured_size = self
                .outputs
                .get(output_name)
                .and_then(|o| o.configured_size);
            let entry = self.ensure_output_state(output_name, configured_size);
            let react = entry.autohide.set_overlapping(overlapping);
            return PointerAction::default().merge(react);
        }
        let configured_size = self
            .outputs
            .get(output_name)
            .and_then(|o| o.configured_size);
        let entry = self.ensure_output_state(output_name, configured_size);
        let react = entry.autohide.startup_reaction();
        PointerAction::default().merge(react)
    }

    pub(super) fn handle_output_removed(&mut self, output_name: &str) {
        self.outputs.remove(output_name);
        if self
            .active_menu
            .as_ref()
            .is_some_and(|(menu, _)| menu.output_name == output_name)
        {
            self.active_menu = None;
        }
    }

    pub(super) fn handle_pointer_left_click(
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

    pub(super) fn handle_output_scale_changed(&mut self, output_name: &str, scale: f64) {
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
}
