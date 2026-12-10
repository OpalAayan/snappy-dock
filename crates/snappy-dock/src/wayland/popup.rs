//! `xdg_popup` lifecycle, positioning, tooltip delay scheduling, and context menu sync.

use std::time::Duration;

use calloop::timer::{TimeoutAction, Timer};
use smithay_client_toolkit::{
    compositor::Region,
    shell::{
        wlr_layer::SurfaceKind,
        xdg::{
            XdgPositioner,
            popup::{Popup, PopupConfigure, PopupHandler},
        },
    },
    shm::slot::SlotPool,
};
use snappy_core::config::Position;
use snappy_core::state::Rect;
use wayland_client::{
    Connection, Proxy, QueueHandle,
    protocol::{wl_seat, wl_shm},
};
use wayland_protocols::{
    wp::{
        fractional_scale::v1::client::wp_fractional_scale_v1::WpFractionalScaleV1,
        viewporter::client::wp_viewport::WpViewport,
    },
    xdg::shell::client::xdg_positioner,
};

use super::hidpi::compute_physical_buffer_size;
use super::surface::ensure_pool_bounded;
use super::{DockView, MenuSyncOutcome, PopupContentKind, PopupLaunch, WaylandDock};
use crate::menu::POPUP_EDGE_GAP;

const TOOLTIP_DELAY_MS: u64 = 300;

pub(super) struct ActivePopup {
    pub kind: PopupContentKind,
    pub output_name: String,
    pub popup: Popup,
    pub pool: SlotPool,
    pub viewport: Option<WpViewport>,
    pub fractional_scale_obj: Option<WpFractionalScaleV1>,
    pub fractional_scale: Option<f64>,
    pub scale_factor: i32,
    pub logical_size: (u32, u32),
    pub anchor_rect: Rect,
    pub configured: bool,
    pub reposition_token: u32,
}

impl Drop for ActivePopup {
    fn drop(&mut self) {
        if let Some(fs) = self.fractional_scale_obj.take() {
            fs.destroy();
        }
        if let Some(vp) = self.viewport.take() {
            vp.destroy();
        }
    }
}

/// Computes `xdg_positioner` anchor edge, gravity, offset, and constraints matching
/// `DockItem.qml` (`8px` gap away from dock edge, `SlideX | SlideY | FlipX | FlipY`).
pub fn popup_positioner_params(
    pos: Position,
) -> (
    xdg_positioner::Anchor,
    xdg_positioner::Gravity,
    (i32, i32),
    xdg_positioner::ConstraintAdjustment,
) {
    let (anchor, gravity, offset) = match pos {
        Position::Bottom => (
            xdg_positioner::Anchor::Top,
            xdg_positioner::Gravity::Top,
            (0, -POPUP_EDGE_GAP),
        ),
        Position::Top => (
            xdg_positioner::Anchor::Bottom,
            xdg_positioner::Gravity::Bottom,
            (0, POPUP_EDGE_GAP),
        ),
        Position::Left => (
            xdg_positioner::Anchor::Right,
            xdg_positioner::Gravity::Right,
            (POPUP_EDGE_GAP, 0),
        ),
        Position::Right => (
            xdg_positioner::Anchor::Left,
            xdg_positioner::Gravity::Left,
            (-POPUP_EDGE_GAP, 0),
        ),
    };
    let constraint = xdg_positioner::ConstraintAdjustment::SlideX
        | xdg_positioner::ConstraintAdjustment::SlideY
        | xdg_positioner::ConstraintAdjustment::FlipX
        | xdg_positioner::ConstraintAdjustment::FlipY;
    (anchor, gravity, offset, constraint)
}

fn configure_popup_positioner(
    positioner: &XdgPositioner,
    pos: Position,
    anchor_rect: Rect,
    logical_size: (u32, u32),
) {
    let (anchor, gravity, offset, constraint) = popup_positioner_params(pos);
    positioner.set_size(logical_size.0.max(1) as i32, logical_size.1.max(1) as i32);
    positioner.set_anchor_rect(
        anchor_rect.x,
        anchor_rect.y,
        anchor_rect.width.max(1),
        anchor_rect.height.max(1),
    );
    positioner.set_anchor(anchor);
    positioner.set_gravity(gravity);
    positioner.set_offset(offset.0, offset.1);
    positioner.set_constraint_adjustment(constraint);
}

impl<V: DockView + 'static> WaylandDock<V> {
    /// Destroys any active tooltip and context menu popups and unlocks dock state cleanly.
    pub fn close_all_popups(&mut self) {
        self.cancel_tooltip_timer_and_hide();
        self.close_menu_popup();
    }

    /// Synchronizes any open context menu after WM state or item changes (closing if app gone,
    /// falling back to Main if active window vanished, or resizing/redrawing live).
    pub fn refresh_active_menu(&mut self) {
        if self.menu_popup.is_none() {
            return;
        }
        match self.view.sync_context_menu() {
            MenuSyncOutcome::Unchanged => {}
            MenuSyncOutcome::Redraw(launch) => {
                self.reposition_or_redraw_menu(launch);
            }
            MenuSyncOutcome::Close => {
                self.close_menu_popup();
            }
        }
    }

    pub(super) fn cancel_tooltip_timer_and_hide(&mut self) {
        if let Some(tok) = self.tooltip_timer.take()
            && let Some(ref handle) = self.loop_handle
        {
            handle.remove(tok);
        }
        self.tooltip_pending_item = None;
        self.tooltip_popup = None;
    }

    /// Refreshes any open popups or dock surfaces that were deferred while `TextEngine` warmed up.
    pub fn on_text_engine_ready(&mut self) {
        if self.menu_popup.as_ref().is_some_and(|p| p.configured) {
            self.render_active_popup(PopupContentKind::ContextMenu);
        }
        if self.tooltip_popup.as_ref().is_some_and(|p| p.configured) {
            self.render_active_popup(PopupContentKind::Tooltip);
        } else if self.menu_popup.is_none()
            && self.tooltip_popup.is_none()
            && self.tooltip_timer.is_none()
            && let Some((out, pending_idx)) = self.tooltip_pending_item.clone()
            && let Some((idx, launch)) = self.view.hovered_tooltip_target(&out)
            && idx == pending_idx
        {
            self.open_popup(PopupContentKind::Tooltip, &out, launch, None);
        }
        if self.view.needs_text_for_dock_surface() {
            self.redraw_all();
        }
    }

    pub(super) fn schedule_tooltip_check(&mut self, output_name: &str) {
        if self.menu_popup.is_some() {
            self.cancel_tooltip_timer_and_hide();
            return;
        }

        let Some(item_idx) = self.view.hovered_item_index(output_name) else {
            self.cancel_tooltip_timer_and_hide();
            return;
        };

        if self
            .tooltip_pending_item
            .as_ref()
            .is_some_and(|(o, i)| o == output_name && *i == item_idx)
        {
            return;
        }

        self.cancel_tooltip_timer_and_hide();
        self.tooltip_pending_item = Some((output_name.to_string(), item_idx));

        let Some(ref handle) = self.loop_handle else {
            return;
        };
        let out = output_name.to_string();
        let timer = Timer::from_duration(Duration::from_millis(TOOLTIP_DELAY_MS));
        match handle.insert_source(timer, move |_, _, dock| {
            dock.tooltip_timer = None;
            if dock.menu_popup.is_some() {
                dock.tooltip_pending_item = None;
                return TimeoutAction::Drop;
            }
            if let Some((idx, launch)) = dock.view.hovered_tooltip_target(&out)
                && dock
                    .tooltip_pending_item
                    .as_ref()
                    .is_some_and(|(po, pi)| po == &out && *pi == idx)
            {
                dock.open_popup(PopupContentKind::Tooltip, &out, launch, None);
            }
            TimeoutAction::Drop
        }) {
            Ok(tok) => {
                self.tooltip_timer = Some(tok);
            }
            Err(err) => {
                tracing::warn!("Failed to schedule tooltip timer: {err}");
            }
        }
    }

    pub(super) fn open_popup(
        &mut self,
        kind: PopupContentKind,
        output_name: &str,
        launch: PopupLaunch,
        grab: Option<(&wl_seat::WlSeat, u32)>,
    ) {
        match kind {
            PopupContentKind::Tooltip => self.tooltip_popup = None,
            PopupContentKind::ContextMenu => self.menu_popup = None,
        }
        self.prune_stale_pointer_surfaces();

        let Some(parent_surface) = self.surfaces.iter().find(|s| s.output_name == output_name)
        else {
            return;
        };
        let parent_scale_factor = parent_surface.scale_factor;
        let parent_fractional = parent_surface.fractional_scale;

        let wl_surface = self.compositor_state.create_surface(&self.qh);
        let viewport = self
            .viewporter
            .as_ref()
            .map(|vp| vp.get_viewport(&wl_surface, &self.qh, ()));
        let fractional_scale_obj = self
            .fractional_scale_mgr
            .as_ref()
            .map(|mgr| mgr.get_fractional_scale(&wl_surface, &self.qh, wl_surface.clone()));

        let positioner = match XdgPositioner::new(&self.xdg_shell) {
            Ok(p) => p,
            Err(err) => {
                tracing::warn!("Failed to create xdg_positioner for popup: {err}");
                if let Some(fs) = fractional_scale_obj {
                    fs.destroy();
                }
                if let Some(vp) = viewport {
                    vp.destroy();
                }
                wl_surface.destroy();
                return;
            }
        };
        configure_popup_positioner(
            &positioner,
            self.view.config().position,
            launch.anchor_rect,
            launch.logical_size,
        );

        let popup = match Popup::from_surface(
            None,
            &positioner,
            &self.qh,
            wl_surface.clone(),
            &self.xdg_shell,
        ) {
            Ok(p) => p,
            Err(err) => {
                tracing::warn!("Failed to create xdg_popup for {output_name}: {err}");
                if let Some(fs) = fractional_scale_obj {
                    fs.destroy();
                }
                if let Some(vp) = viewport {
                    vp.destroy();
                }
                wl_surface.destroy();
                return;
            }
        };

        // Associate popup with the parent layer surface BEFORE initial wl_surface.commit().
        match parent_surface.layer.kind() {
            SurfaceKind::Wlr(wlr_layer) => wlr_layer.get_popup(popup.xdg_popup()),
            _ => {
                tracing::warn!("Unsupported layer surface kind for get_popup");
                if let Some(fs) = fractional_scale_obj {
                    fs.destroy();
                }
                if let Some(vp) = viewport {
                    vp.destroy();
                }
                return;
            }
        }

        if kind == PopupContentKind::Tooltip {
            // Tooltips must never steal focus or intercept pointer clicks.
            match Region::new(&self.compositor_state) {
                Ok(empty_region) => {
                    popup
                        .wl_surface()
                        .set_input_region(Some(empty_region.wl_region()));
                }
                Err(err) => {
                    tracing::warn!("Failed to set empty tooltip input region: {err}");
                }
            }
        } else if let Some((seat, serial)) = grab {
            popup.xdg_popup().grab(seat, serial);
        }

        let initial_bytes = (launch.logical_size.0.max(1) as usize)
            .saturating_mul(2)
            .saturating_mul(launch.logical_size.1.max(1) as usize)
            .saturating_mul(2)
            .saturating_mul(4)
            .max(4096);
        let pool = match SlotPool::new(initial_bytes, &self.shm) {
            Ok(pool) => pool,
            Err(err) => {
                tracing::warn!("Failed to create wl_shm pool for popup: {err}");
                if let Some(fs) = fractional_scale_obj {
                    fs.destroy();
                }
                if let Some(vp) = viewport {
                    vp.destroy();
                }
                return;
            }
        };

        popup.wl_surface().commit();

        let active = ActivePopup {
            kind,
            output_name: output_name.to_string(),
            popup,
            pool,
            viewport,
            fractional_scale_obj,
            fractional_scale: parent_fractional,
            scale_factor: parent_scale_factor,
            logical_size: launch.logical_size,
            anchor_rect: launch.anchor_rect,
            configured: false,
            reposition_token: 0,
        };

        match kind {
            PopupContentKind::Tooltip => self.tooltip_popup = Some(active),
            PopupContentKind::ContextMenu => self.menu_popup = Some(active),
        }
    }

    pub(super) fn close_menu_popup(&mut self) {
        let had_popup = self.menu_popup.take().is_some();
        if had_popup {
            self.prune_stale_pointer_surfaces();
        }
        for (out_name, action) in self.view.close_all_context_menus() {
            if let Some(idx) = self.surfaces.iter().position(|s| s.output_name == out_name) {
                self.apply_pointer_action(idx, &out_name, action);
            }
        }
    }

    pub(super) fn reposition_or_redraw_menu(&mut self, launch: PopupLaunch) {
        let Some(ref mut active) = self.menu_popup else {
            return;
        };
        let size_changed = active.logical_size != launch.logical_size;
        let anchor_changed = active.anchor_rect != launch.anchor_rect;
        active.logical_size = launch.logical_size;
        active.anchor_rect = launch.anchor_rect;

        if (size_changed || anchor_changed) && active.popup.xdg_popup().version() >= 3 {
            match XdgPositioner::new(&self.xdg_shell) {
                Ok(positioner) => {
                    configure_popup_positioner(
                        &positioner,
                        self.view.config().position,
                        launch.anchor_rect,
                        launch.logical_size,
                    );
                    active.reposition_token = active.reposition_token.wrapping_add(1);
                    let token = active.reposition_token;
                    active.popup.reposition(&positioner, token);
                }
                Err(err) => {
                    tracing::warn!("Failed to create xdg_positioner for menu reposition: {err}");
                }
            }
        } else if active.configured {
            self.render_active_popup(PopupContentKind::ContextMenu);
        }
    }

    pub(super) fn render_active_popup(&mut self, kind: PopupContentKind) {
        let active = match kind {
            PopupContentKind::Tooltip => self.tooltip_popup.as_mut(),
            PopupContentKind::ContextMenu => self.menu_popup.as_mut(),
        };
        let Some(active) = active else {
            return;
        };
        if !active.configured {
            return;
        }

        let logical_w = active.logical_size.0.max(1);
        let logical_h = active.logical_size.1.max(1);
        let (phys_w, phys_h, effective_scale, use_viewport) = compute_physical_buffer_size(
            logical_w,
            logical_h,
            active.fractional_scale,
            active.viewport.is_some(),
            active.scale_factor,
        );
        let stride = phys_w.saturating_mul(4);
        let (Ok(w_i32), Ok(h_i32), Ok(stride_i32)) = (
            i32::try_from(phys_w),
            i32::try_from(phys_h),
            i32::try_from(stride),
        ) else {
            return;
        };

        let frame_bytes = (phys_h as usize).saturating_mul(stride as usize);
        ensure_pool_bounded(&mut active.pool, frame_bytes, &self.shm);

        let (buffer, canvas) =
            match active
                .pool
                .create_buffer(w_i32, h_i32, stride_i32, wl_shm::Format::Argb8888)
            {
                Ok(pair) => pair,
                Err(err) => {
                    tracing::warn!("Failed to create wl_shm buffer for popup: {err}");
                    return;
                }
            };

        match active.kind {
            PopupContentKind::Tooltip => {
                self.view.render_tooltip_popup(
                    &active.output_name,
                    effective_scale,
                    canvas,
                    phys_w,
                    phys_h,
                );
            }
            PopupContentKind::ContextMenu => {
                self.view
                    .render_menu_popup(effective_scale, canvas, phys_w, phys_h);
            }
        }

        let wl_surface = active.popup.wl_surface().clone();
        if use_viewport {
            wl_surface.set_buffer_scale(1);
            if let Some(ref vp) = active.viewport {
                vp.set_destination(logical_w as i32, logical_h as i32);
            }
        } else {
            wl_surface.set_buffer_scale(active.scale_factor.max(1));
        }

        if let Err(err) = buffer.attach_to(&wl_surface) {
            tracing::warn!("Failed to attach popup wl_buffer: {err}");
            return;
        }
        active
            .popup
            .xdg_surface()
            .set_window_geometry(0, 0, logical_w as i32, logical_h as i32);
        wl_surface.damage_buffer(0, 0, w_i32, h_i32);
        wl_surface.commit();
    }
}

impl<V: DockView + 'static> PopupHandler for WaylandDock<V> {
    fn configure(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        popup: &Popup,
        _config: PopupConfigure,
    ) {
        if let Some(ref mut active) = self.tooltip_popup
            && active.popup == *popup
        {
            active.configured = true;
            self.render_active_popup(PopupContentKind::Tooltip);
            return;
        }
        if let Some(ref mut active) = self.menu_popup
            && active.popup == *popup
        {
            active.configured = true;
            self.render_active_popup(PopupContentKind::ContextMenu);
        }
    }

    fn done(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, popup: &Popup) {
        if self
            .tooltip_popup
            .as_ref()
            .is_some_and(|p| p.popup == *popup)
        {
            self.tooltip_popup = None;
            return;
        }
        if self.menu_popup.as_ref().is_some_and(|p| p.popup == *popup) {
            self.close_menu_popup();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popup_positioner_params_match_dock_edges() {
        let (a, g, o, c) = popup_positioner_params(Position::Bottom);
        assert_eq!(a, xdg_positioner::Anchor::Top);
        assert_eq!(g, xdg_positioner::Gravity::Top);
        assert_eq!(o, (0, -POPUP_EDGE_GAP));
        assert!(c.contains(xdg_positioner::ConstraintAdjustment::FlipY));
        assert!(c.contains(xdg_positioner::ConstraintAdjustment::SlideX));

        assert_eq!(
            popup_positioner_params(Position::Top).2,
            (0, POPUP_EDGE_GAP)
        );
        assert_eq!(
            popup_positioner_params(Position::Left).2,
            (POPUP_EDGE_GAP, 0)
        );
        assert_eq!(
            popup_positioner_params(Position::Right).2,
            (-POPUP_EDGE_GAP, 0)
        );
    }
}
