//! Layer-shell output surfaces, VSync frame timing, SHM pool bounding, and compositor handlers.

use smithay_client_toolkit::{
    compositor::{CompositorHandler, Region},
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::SeatState,
    shell::{
        WaylandSurface,
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
        xdg::window::{Window, WindowConfigure, WindowHandler},
    },
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use snappy_core::config::{
    Alignment, DockConfig, ExclusiveZone, Layer as ConfigLayer, Margins, Position,
};
use snappy_core::state::Rect;
use wayland_client::{
    Connection, Proxy, QueueHandle,
    protocol::{wl_output, wl_shm, wl_surface},
};
use wayland_protocols::wp::{
    fractional_scale::v1::client::wp_fractional_scale_v1::WpFractionalScaleV1,
    viewporter::client::wp_viewport::WpViewport,
};

use super::hidpi::compute_physical_buffer_size;
use super::{DockView, PopupContentKind, SurfaceMetrics, WaylandDock};

const LAYER_NAMESPACE: &str = "snappy-dock";

pub(super) struct OutputDockSurface {
    pub output: wl_output::WlOutput,
    pub output_name: String,
    pub scale_factor: i32,
    pub fractional_scale: Option<f64>,
    pub viewport: Option<WpViewport>,
    pub fractional_scale_obj: Option<WpFractionalScaleV1>,
    pub layer: LayerSurface,
    pub pool: SlotPool,
    pub configured: bool,
    pub configured_size: Option<(u32, u32)>,
    pub requested_size: (u32, u32),
    pub frame_pending: bool,
    pub dirty: bool,
    pub last_frame_time_ms: Option<u32>,
    pub last_input_rect: Option<Rect>,
}

impl Drop for OutputDockSurface {
    fn drop(&mut self) {
        if let Some(fs) = self.fractional_scale_obj.take() {
            fs.destroy();
        }
        if let Some(vp) = self.viewport.take() {
            vp.destroy();
        }
    }
}

/// Computes `dt` in seconds from `wl_surface.frame` millisecond timestamps.
///
/// Handles `u32` wraparound (`u32::MAX -> 16`), `dt == 0`, backwards compositor jitter
/// (modular delta >= `0x8000_0000`), and multi-second suspend/resume spikes clamped to
/// `[1.0/500.0, 0.05]`.
pub fn compute_frame_dt(prev_ms: Option<u32>, now_ms: u32) -> f64 {
    const MIN_DT: f64 = 1.0 / 500.0;
    const MAX_DT: f64 = 0.05;
    const DEFAULT_DT: f64 = 1.0 / 120.0;

    let Some(prev) = prev_ms else {
        return DEFAULT_DT;
    };
    let delta_ms = now_ms.wrapping_sub(prev);
    // Treat zero or signed-negative modular deltas (backwards compositor jitter)
    // as zero elapsed time clamped to MIN_DT rather than a 49-day jump.
    if delta_ms == 0 || delta_ms >= 0x8000_0000 {
        return MIN_DT;
    }
    (delta_ms as f64 / 1000.0).clamp(MIN_DT, MAX_DT)
}

/// Shrinks/recreates a `SlotPool` if it grew far past the current frame's memory footprint
/// (e.g., after temporary HiDPI scale or full-width size spikes).
pub(super) fn ensure_pool_bounded(pool: &mut SlotPool, frame_bytes: usize, shm: &Shm) {
    let high_water = frame_bytes.saturating_mul(8).max(65_536);
    if pool.len() > high_water {
        let target = frame_bytes.saturating_mul(2).max(4096);
        match SlotPool::new(target, shm) {
            Ok(fresh) => {
                tracing::debug!(
                    old_bytes = pool.len(),
                    new_bytes = fresh.len(),
                    "Recycled oversized wl_shm SlotPool"
                );
                *pool = fresh;
            }
            Err(err) => {
                tracing::debug!("Failed to recycle oversized wl_shm SlotPool: {err}");
            }
        }
    }
}

/// Computes `zwlr_layer_surface_v1` edge anchors matching `Dock.qml` lines 564–569.
pub fn compute_layer_anchor(pos: Position, align: Alignment, full_width: bool) -> Anchor {
    let is_top = pos == Position::Top;
    let is_bottom = pos == Position::Bottom;
    let is_left = pos == Position::Left;
    let is_right = pos == Position::Right;
    let is_vertical = pos.is_vertical();
    let is_horizontal = pos.is_horizontal();

    let mut anchor = Anchor::empty();
    if is_top || (is_vertical && (full_width || align == Alignment::Start)) {
        anchor |= Anchor::TOP;
    }
    if is_bottom || (is_vertical && (full_width || align == Alignment::End)) {
        anchor |= Anchor::BOTTOM;
    }
    if is_left || (is_horizontal && (full_width || align == Alignment::Start)) {
        anchor |= Anchor::LEFT;
    }
    if is_right || (is_horizontal && (full_width || align == Alignment::End)) {
        anchor |= Anchor::RIGHT;
    }
    anchor
}

/// Computes `(top, right, bottom, left)` layer-shell margins matching `Dock.qml` lines 576–589.
///
/// When `autohide_enabled` is `true`, the primary anchored screen-edge margin is forced to `0`
/// (and folded inside `DockLayout::edge_padding` instead) so there is zero dead zone at the edge.
pub fn compute_layer_margins(
    pos: Position,
    align: Alignment,
    full_width: bool,
    margins: Margins,
    autohide_enabled: bool,
) -> (i32, i32, i32, i32) {
    let top = if (!autohide_enabled && pos == Position::Top)
        || (!full_width && pos.is_vertical() && align == Alignment::Start)
    {
        margins.top as i32
    } else {
        0
    };

    let bottom = if (!autohide_enabled && pos == Position::Bottom)
        || (!full_width && pos.is_vertical() && align == Alignment::End)
    {
        margins.bottom as i32
    } else {
        0
    };

    let left = if (!autohide_enabled && pos == Position::Left)
        || (!full_width && pos.is_horizontal() && align == Alignment::Start)
    {
        margins.left as i32
    } else {
        0
    };

    let right = if (!autohide_enabled && pos == Position::Right)
        || (!full_width && pos.is_horizontal() && align == Alignment::End)
    {
        margins.right as i32
    } else {
        0
    };

    (top, right, bottom, left)
}

/// Maps `snappy_core::config::Layer` to SCTK's `wlr_layer::Layer`.
pub fn map_layer(layer: ConfigLayer) -> Layer {
    match layer {
        ConfigLayer::Background => Layer::Background,
        ConfigLayer::Bottom => Layer::Bottom,
        ConfigLayer::Top => Layer::Top,
        ConfigLayer::Overlay => Layer::Overlay,
    }
}

/// Computes the `zwlr_layer_surface_v1` exclusive zone in logical pixels.
pub fn compute_exclusive_zone(cfg: &DockConfig, cross_axis_thickness: u32) -> i32 {
    if cfg.autohide_mode.is_enabled() {
        return 0;
    }
    match cfg.exclusive_zone {
        ExclusiveZone::Off => 0,
        ExclusiveZone::Fixed(px) => px as i32,
        ExclusiveZone::Auto => {
            let primary_edge_margin = match cfg.position {
                Position::Top => cfg.margins.top,
                Position::Bottom => cfg.margins.bottom,
                Position::Left => cfg.margins.left,
                Position::Right => cfg.margins.right,
            };
            cross_axis_thickness.saturating_add(primary_edge_margin) as i32
        }
    }
}

fn compute_requested_size(cfg: &DockConfig, metrics: SurfaceMetrics) -> (u32, u32) {
    let w = metrics.surface_width.max(1);
    let h = metrics.surface_height.max(1);
    if cfg.full_width {
        if cfg.position.is_horizontal() {
            (0, h)
        } else {
            (w, 0)
        }
    } else {
        (w, h)
    }
}

impl<V: DockView + 'static> WaylandDock<V> {
    /// Recomputes metrics and schedules redraws across all configured output surfaces.
    pub fn redraw_all(&mut self) {
        for idx in 0..self.surfaces.len() {
            if !self.surfaces[idx].configured {
                continue;
            }
            let output_name = self.surfaces[idx].output_name.clone();
            let configured_size = self.surfaces[idx].configured_size;
            let metrics = self.view.surface_metrics(&output_name, configured_size);

            let cfg = self.view.config();
            let new_requested = compute_requested_size(cfg, metrics);
            if new_requested != self.surfaces[idx].requested_size {
                let ez = compute_exclusive_zone(cfg, metrics.cross_axis_thickness);
                self.surfaces[idx]
                    .layer
                    .set_size(new_requested.0, new_requested.1);
                self.surfaces[idx].layer.set_exclusive_zone(ez);
                self.surfaces[idx].requested_size = new_requested;
            }

            self.schedule_draw(idx);
        }
    }

    /// Reapplies layer, anchor, margin, exclusive zone, and size across all surfaces.
    pub fn reconfigure_all(&mut self) {
        self.close_all_popups();
        self.cancel_all_timers();
        for idx in 0..self.surfaces.len() {
            let output_name = self.surfaces[idx].output_name.clone();
            let configured_size = self.surfaces[idx].configured_size;
            let metrics = self.view.surface_metrics(&output_name, configured_size);

            let cfg = self.view.config();
            let layer_val = map_layer(cfg.layer);
            let anchor = compute_layer_anchor(cfg.position, cfg.alignment, cfg.full_width);
            let (top, right, bottom, left) = compute_layer_margins(
                cfg.position,
                cfg.alignment,
                cfg.full_width,
                cfg.margins,
                cfg.autohide_mode.is_enabled(),
            );
            let ez = compute_exclusive_zone(cfg, metrics.cross_axis_thickness);
            let new_requested = compute_requested_size(cfg, metrics);

            let layer = &self.surfaces[idx].layer;
            layer.set_layer(layer_val);
            layer.set_anchor(anchor);
            layer.set_margin(top, right, bottom, left);
            layer.set_exclusive_zone(ez);
            layer.set_size(new_requested.0, new_requested.1);
            let old_req = self.surfaces[idx].requested_size;
            let axis_mode_changed =
                (old_req.0 == 0, old_req.1 == 0) != (new_requested.0 == 0, new_requested.1 == 0);
            if axis_mode_changed {
                self.surfaces[idx].configured_size = None;
            }
            self.surfaces[idx].requested_size = new_requested;
            self.surfaces[idx].last_input_rect = None;

            if axis_mode_changed && (new_requested.0 == 0 || new_requested.1 == 0) {
                self.surfaces[idx].layer.commit();
            } else if self.surfaces[idx].configured {
                self.schedule_draw(idx);
            } else {
                self.surfaces[idx].layer.commit();
            }
        }
    }

    pub(super) fn resolve_output_info(&self, output: &wl_output::WlOutput) -> (String, i32) {
        match self.output_state.info(output) {
            Some(info) => {
                let name = info
                    .name
                    .clone()
                    .unwrap_or_else(|| format!("wl_output-{}", info.id));
                (name, info.scale_factor.max(1))
            }
            None => (format!("wl_output-{}", output.id().protocol_id()), 1),
        }
    }

    pub(super) fn create_surface_for_output(&mut self, output: wl_output::WlOutput) {
        if self.surfaces.iter().any(|s| s.output == output) {
            return;
        }

        let (output_name, scale_factor) = self.resolve_output_info(&output);
        let wl_surface = self.compositor_state.create_surface(&self.qh);

        let viewport = self
            .viewporter
            .as_ref()
            .map(|vp| vp.get_viewport(&wl_surface, &self.qh, ()));
        let fractional_scale_obj = self
            .fractional_scale_mgr
            .as_ref()
            .map(|mgr| mgr.get_fractional_scale(&wl_surface, &self.qh, wl_surface.clone()));

        let metrics = self.view.surface_metrics(&output_name, None);
        let cfg = self.view.config();
        let layer_val = map_layer(cfg.layer);
        let anchor = compute_layer_anchor(cfg.position, cfg.alignment, cfg.full_width);
        let (top, right, bottom, left) = compute_layer_margins(
            cfg.position,
            cfg.alignment,
            cfg.full_width,
            cfg.margins,
            cfg.autohide_mode.is_enabled(),
        );
        let ez = compute_exclusive_zone(cfg, metrics.cross_axis_thickness);
        let requested_size = compute_requested_size(cfg, metrics);

        let initial_bytes = (metrics.surface_width.max(1) as usize)
            .saturating_mul((scale_factor.max(1) as usize).max(2))
            .saturating_mul(metrics.surface_height.max(1) as usize)
            .saturating_mul((scale_factor.max(1) as usize).max(2))
            .saturating_mul(4)
            .max(4096);

        let pool = match SlotPool::new(initial_bytes, &self.shm) {
            Ok(pool) => pool,
            Err(err) => {
                tracing::error!("Failed to create wl_shm SlotPool for {output_name}: {err}");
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

        let layer = self.layer_shell.create_layer_surface(
            &self.qh,
            wl_surface,
            layer_val,
            Some(LAYER_NAMESPACE),
            Some(&output),
        );
        layer.set_anchor(anchor);
        layer.set_margin(top, right, bottom, left);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.set_exclusive_zone(ez);
        layer.set_size(requested_size.0, requested_size.1);
        layer.commit();

        let initial_fractional_scale = if viewport.is_some() && fractional_scale_obj.is_some() {
            self.view
                .initial_output_scale(&output_name)
                .filter(|s| s.is_finite() && *s > 0.0)
                .map(|s| s.max(0.5))
        } else {
            None
        };
        let initial_effective_scale = initial_fractional_scale.unwrap_or(scale_factor as f64);

        tracing::info!(
            "Created layer surface for output {output_name} (scale={scale_factor}, initial_effective_scale={initial_effective_scale:.2}, size={requested_size:?})"
        );

        self.surfaces.push(OutputDockSurface {
            output,
            output_name: output_name.clone(),
            scale_factor,
            fractional_scale: initial_fractional_scale,
            viewport,
            fractional_scale_obj,
            layer,
            pool,
            configured: false,
            configured_size: None,
            requested_size,
            frame_pending: false,
            dirty: false,
            last_frame_time_ms: None,
            last_input_rect: None,
        });

        self.view
            .on_output_scale_changed(&output_name, initial_effective_scale);
        if self.loop_handle.is_some() {
            let idx = self.surfaces.len().saturating_sub(1);
            let action = self.view.on_output_added(&output_name);
            self.apply_pointer_action(idx, &output_name, action);
        }
    }

    pub(super) fn schedule_draw(&mut self, idx: usize) {
        if idx >= self.surfaces.len() {
            return;
        }
        self.surfaces[idx].dirty = true;
        if self.surfaces[idx].configured && !self.surfaces[idx].frame_pending {
            self.render_and_commit(idx, Some(1.0 / 120.0));
        }
    }

    pub(super) fn render_and_commit(&mut self, idx: usize, dt_opt: Option<f64>) {
        if idx >= self.surfaces.len() || !self.surfaces[idx].configured {
            return;
        }

        let output_name = self.surfaces[idx].output_name.clone();
        let configured_size = self.surfaces[idx].configured_size;
        self.surfaces[idx].dirty = false;

        let still_animating = match dt_opt {
            Some(dt) => self.view.step_animation(&output_name, configured_size, dt),
            None => false,
        };

        let metrics = self.view.surface_metrics(&output_name, configured_size);
        let logical_w = metrics.surface_width.max(1);
        let logical_h = metrics.surface_height.max(1);

        let (phys_w, phys_h, effective_scale, use_viewport) = compute_physical_buffer_size(
            logical_w,
            logical_h,
            self.surfaces[idx].fractional_scale,
            self.surfaces[idx].viewport.is_some(),
            self.surfaces[idx].scale_factor,
        );
        let stride = phys_w.saturating_mul(4);

        let (Ok(w_i32), Ok(h_i32), Ok(stride_i32)) = (
            i32::try_from(phys_w),
            i32::try_from(phys_h),
            i32::try_from(stride),
        ) else {
            tracing::warn!("Surface dimensions overflow i32 on {output_name}: {phys_w}x{phys_h}");
            return;
        };

        let frame_bytes = (phys_h as usize).saturating_mul(stride as usize);
        ensure_pool_bounded(&mut self.surfaces[idx].pool, frame_bytes, &self.shm);

        let (buffer, canvas) = match self.surfaces[idx].pool.create_buffer(
            w_i32,
            h_i32,
            stride_i32,
            wl_shm::Format::Argb8888,
        ) {
            Ok(pair) => pair,
            Err(err) => {
                tracing::error!("Failed to allocate wl_shm buffer for {output_name}: {err}");
                return;
            }
        };

        self.view.render_surface(
            &output_name,
            configured_size,
            effective_scale,
            canvas,
            phys_w,
            phys_h,
        );

        let wl_surface = self.surfaces[idx].layer.wl_surface().clone();
        if use_viewport {
            wl_surface.set_buffer_scale(1);
            if let Some(ref vp) = self.surfaces[idx].viewport {
                vp.set_destination(logical_w as i32, logical_h as i32);
            }
        } else {
            wl_surface.set_buffer_scale(self.surfaces[idx].scale_factor.max(1));
        }

        if self.surfaces[idx].last_input_rect != Some(metrics.input_rect) {
            match Region::new(&self.compositor_state) {
                Ok(region) => {
                    let r = metrics.input_rect;
                    if r.width > 0 && r.height > 0 {
                        region.add(r.x, r.y, r.width, r.height);
                    }
                    wl_surface.set_input_region(Some(region.wl_region()));
                    self.surfaces[idx].last_input_rect = Some(metrics.input_rect);
                }
                Err(err) => {
                    tracing::warn!("Failed to create input region for {output_name}: {err}");
                }
            }
        }

        if let Err(err) = buffer.attach_to(&wl_surface) {
            tracing::error!("Failed to attach wl_buffer on {output_name}: {err}");
            return;
        }

        if still_animating || self.surfaces[idx].dirty {
            // Never request a second frame callback while one is already in flight.
            if !self.surfaces[idx].frame_pending {
                wl_surface.frame(&self.qh, wl_surface.clone());
                self.surfaces[idx].frame_pending = true;
            }
        } else if !self.surfaces[idx].frame_pending {
            self.surfaces[idx].last_frame_time_ms = None;
        }

        wl_surface.damage_buffer(0, 0, w_i32, h_i32);
        self.surfaces[idx].layer.commit();
    }

    pub(super) fn surface_index_for_wl(&self, surface: &wl_surface::WlSurface) -> Option<usize> {
        self.surfaces
            .iter()
            .position(|s| s.layer.wl_surface() == surface)
    }

    fn cleanup_removed_output_state(&mut self, name: &str) {
        self.cancel_output_timers_for(name);
        let tooltip_matches = self
            .tooltip_popup
            .as_ref()
            .is_some_and(|p| p.output_name == name)
            || self
                .tooltip_pending_item
                .as_ref()
                .is_some_and(|(o, _)| o == name);
        if tooltip_matches {
            self.cancel_tooltip_timer_and_hide();
        }
        if self
            .menu_popup
            .as_ref()
            .is_some_and(|p| p.output_name == name)
        {
            self.close_menu_popup();
        }
        self.view.on_output_removed(name);
    }

    fn remove_surfaces_matching<F>(&mut self, mut predicate: F)
    where
        F: FnMut(&OutputDockSurface) -> bool,
    {
        let mut removed_names = Vec::new();
        let mut i = 0;
        while i < self.surfaces.len() {
            if predicate(&self.surfaces[i]) {
                let removed = self.surfaces.swap_remove(i);
                removed_names.push(removed.output_name.clone());
                // `removed` drops here, destroying its fractional_scale_obj, viewport, layer, and pool.
            } else {
                i += 1;
            }
        }

        for name in &removed_names {
            self.cleanup_removed_output_state(name);
        }
        self.prune_stale_pointer_surfaces();
    }
}

impl<V: DockView + 'static> CompositorHandler for WaylandDock<V> {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        new_factor: i32,
    ) {
        let scale = new_factor.max(1);
        if let Some(ref mut active) = self.tooltip_popup
            && active.popup.wl_surface() == surface
        {
            if active.scale_factor != scale {
                active.scale_factor = scale;
                if active.fractional_scale.is_none() && active.configured {
                    self.render_active_popup(PopupContentKind::Tooltip);
                }
            }
            return;
        }
        if let Some(ref mut active) = self.menu_popup
            && active.popup.wl_surface() == surface
        {
            if active.scale_factor != scale {
                active.scale_factor = scale;
                if active.fractional_scale.is_none() && active.configured {
                    self.render_active_popup(PopupContentKind::ContextMenu);
                }
            }
            return;
        }
        let Some(idx) = self.surface_index_for_wl(surface) else {
            return;
        };
        if self.surfaces[idx].scale_factor != scale {
            self.surfaces[idx].scale_factor = scale;
            if self.surfaces[idx].fractional_scale.is_none() {
                let name = self.surfaces[idx].output_name.clone();
                self.view.on_output_scale_changed(&name, scale as f64);
                if self.surfaces[idx].configured {
                    self.schedule_draw(idx);
                }
            }
        }
    }

    fn transform_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_transform: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        time: u32,
    ) {
        let Some(idx) = self.surface_index_for_wl(surface) else {
            return;
        };
        self.surfaces[idx].frame_pending = false;
        let dt = compute_frame_dt(self.surfaces[idx].last_frame_time_ms, time);
        self.surfaces[idx].last_frame_time_ms = Some(time);
        self.render_and_commit(idx, Some(dt));
        if self.pointer_surface.as_ref() == Some(surface)
            && self.tooltip_popup.is_none()
            && self.tooltip_timer.is_none()
            && self.menu_popup.is_none()
            && let Some(output_name) = self.surfaces.get(idx).map(|s| s.output_name.clone())
        {
            self.schedule_tooltip_check(&output_name);
        }
    }

    fn surface_enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }
}

impl<V: DockView + 'static> OutputHandler for WaylandDock<V> {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        self.create_surface_for_output(output);
    }

    fn update_output(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        let (new_name, new_scale) = self.resolve_output_info(&output);
        let Some(idx) = self.surfaces.iter().position(|s| s.output == output) else {
            return;
        };
        let old_name = self.surfaces[idx].output_name.clone();
        if old_name != new_name {
            self.cleanup_removed_output_state(&old_name);
            self.surfaces[idx].output_name = new_name.clone();
            self.surfaces[idx].scale_factor = new_scale;
            if self.surfaces[idx].fractional_scale.is_none()
                && self.surfaces[idx].viewport.is_some()
                && self.surfaces[idx].fractional_scale_obj.is_some()
            {
                self.surfaces[idx].fractional_scale = self
                    .view
                    .initial_output_scale(&new_name)
                    .filter(|s| s.is_finite() && *s > 0.0)
                    .map(|s| s.max(0.5));
            }
            let effective_scale = self.surfaces[idx]
                .fractional_scale
                .unwrap_or(new_scale as f64);
            self.view
                .on_output_scale_changed(&new_name, effective_scale);
            if self.loop_handle.is_some() {
                let action = self.view.on_output_added(&new_name);
                self.apply_pointer_action(idx, &new_name, action);
            }
            if self.surfaces[idx].configured {
                self.schedule_draw(idx);
            }
        } else if self.surfaces[idx].scale_factor != new_scale {
            self.surfaces[idx].scale_factor = new_scale;
            if self.surfaces[idx].fractional_scale.is_none() {
                self.view
                    .on_output_scale_changed(&new_name, new_scale as f64);
                if self.surfaces[idx].configured {
                    self.schedule_draw(idx);
                }
            }
        }
    }

    fn output_destroyed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        self.remove_surfaces_matching(|s| s.output == output);
    }
}

impl<V: DockView + 'static> LayerShellHandler for WaylandDock<V> {
    fn closed(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, layer: &LayerSurface) {
        self.remove_surfaces_matching(|s| &s.layer == layer);
        if self.surfaces.is_empty() {
            self.request_exit();
        }
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _serial: u32,
    ) {
        let Some(idx) = self.surfaces.iter().position(|s| &s.layer == layer) else {
            return;
        };
        let new_size = if configure.new_size == (0, 0) {
            None
        } else {
            Some(configure.new_size)
        };
        let size_changed = self.surfaces[idx].configured_size != new_size;
        self.surfaces[idx].configured = true;
        self.surfaces[idx].configured_size = new_size;
        self.surfaces[idx].last_input_rect = None;

        if self.surfaces[idx].frame_pending && size_changed {
            // Commit the resized buffer immediately without double-stepping springs or
            // queuing a duplicate wl_surface.frame callback.
            self.render_and_commit(idx, None);
        } else {
            self.schedule_draw(idx);
        }
    }
}

impl<V: DockView + 'static> WindowHandler for WaylandDock<V> {
    fn request_close(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _window: &Window) {}

    fn configure(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _window: &Window,
        _configure: WindowConfigure,
        _serial: u32,
    ) {
    }
}

impl<V: DockView + 'static> ShmHandler for WaylandDock<V> {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl<V: DockView + 'static> ProvidesRegistryState for WaylandDock<V> {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

#[cfg(test)]
mod tests {
    use super::*;
    use snappy_core::config::AutoHideMode;

    #[test]
    fn compute_frame_dt_handles_wraparound_zero_jitter_and_suspend() {
        // First frame defaults to 120 Hz.
        assert!((compute_frame_dt(None, 1234) - 1.0 / 120.0).abs() < 1e-9);

        // Normal 16 ms frame.
        assert!((compute_frame_dt(Some(1000), 1016) - 0.016).abs() < 1e-9);

        // u32 wraparound (~49.7 days uptime): u32::MAX -> 16 = 17 ms.
        assert!((compute_frame_dt(Some(u32::MAX), 16) - 0.017).abs() < 1e-9);

        // Zero delta (duplicate timestamp) clamps to MIN_DT = 1/500.
        assert!((compute_frame_dt(Some(5000), 5000) - 1.0 / 500.0).abs() < 1e-9);

        // Backwards timestamp jitter clamps to MIN_DT instead of jumping to MAX_DT.
        assert!((compute_frame_dt(Some(5000), 4995) - 1.0 / 500.0).abs() < 1e-9);
        assert!((compute_frame_dt(Some(3), u32::MAX - 2) - 1.0 / 500.0).abs() < 1e-9);

        // Multi-second suspend/resume jump clamps to MAX_DT = 0.05 s.
        assert!((compute_frame_dt(Some(1000), 15_000) - 0.05).abs() < 1e-9);
    }

    #[test]
    fn anchor_horizontal_bottom_and_top() {
        assert_eq!(
            compute_layer_anchor(Position::Bottom, Alignment::Center, false),
            Anchor::BOTTOM
        );
        assert_eq!(
            compute_layer_anchor(Position::Bottom, Alignment::Start, false),
            Anchor::BOTTOM | Anchor::LEFT
        );
        assert_eq!(
            compute_layer_anchor(Position::Bottom, Alignment::End, false),
            Anchor::BOTTOM | Anchor::RIGHT
        );
        assert_eq!(
            compute_layer_anchor(Position::Bottom, Alignment::Center, true),
            Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT
        );
        assert_eq!(
            compute_layer_anchor(Position::Top, Alignment::Start, false),
            Anchor::TOP | Anchor::LEFT
        );
        assert_eq!(
            compute_layer_anchor(Position::Top, Alignment::Center, true),
            Anchor::TOP | Anchor::LEFT | Anchor::RIGHT
        );
    }

    #[test]
    fn anchor_vertical_left_and_right() {
        assert_eq!(
            compute_layer_anchor(Position::Left, Alignment::Center, false),
            Anchor::LEFT
        );
        assert_eq!(
            compute_layer_anchor(Position::Left, Alignment::Start, false),
            Anchor::LEFT | Anchor::TOP
        );
        assert_eq!(
            compute_layer_anchor(Position::Left, Alignment::End, false),
            Anchor::LEFT | Anchor::BOTTOM
        );
        assert_eq!(
            compute_layer_anchor(Position::Right, Alignment::Center, true),
            Anchor::RIGHT | Anchor::TOP | Anchor::BOTTOM
        );
    }

    #[test]
    fn margins_match_dock_qml_rules() {
        let m = Margins {
            top: 4,
            right: 8,
            bottom: 12,
            left: 16,
        };

        assert_eq!(
            compute_layer_margins(Position::Bottom, Alignment::Center, false, m, false),
            (0, 0, 12, 0)
        );
        assert_eq!(
            compute_layer_margins(Position::Bottom, Alignment::Start, false, m, false),
            (0, 0, 12, 16)
        );
        assert_eq!(
            compute_layer_margins(Position::Bottom, Alignment::End, false, m, false),
            (0, 8, 12, 0)
        );
        assert_eq!(
            compute_layer_margins(Position::Bottom, Alignment::Start, true, m, false),
            (0, 0, 12, 0)
        );
        assert_eq!(
            compute_layer_margins(Position::Top, Alignment::End, false, m, false),
            (4, 8, 0, 0)
        );
        assert_eq!(
            compute_layer_margins(Position::Left, Alignment::Start, false, m, false),
            (4, 0, 0, 16)
        );
        assert_eq!(
            compute_layer_margins(Position::Right, Alignment::End, false, m, false),
            (0, 8, 12, 0)
        );
        assert_eq!(
            compute_layer_margins(Position::Left, Alignment::Start, true, m, false),
            (0, 0, 0, 16)
        );

        assert_eq!(
            compute_layer_margins(Position::Bottom, Alignment::Center, false, m, true),
            (0, 0, 0, 0)
        );
        assert_eq!(
            compute_layer_margins(Position::Bottom, Alignment::Start, false, m, true),
            (0, 0, 0, 16)
        );
        assert_eq!(
            compute_layer_margins(Position::Top, Alignment::End, false, m, true),
            (0, 8, 0, 0)
        );
        assert_eq!(
            compute_layer_margins(Position::Left, Alignment::Start, false, m, true),
            (4, 0, 0, 0)
        );
        assert_eq!(
            compute_layer_margins(Position::Right, Alignment::End, false, m, true),
            (0, 0, 12, 0)
        );
    }

    #[test]
    fn exclusive_zone_modes_and_autohide_override() {
        let mut cfg = DockConfig {
            position: Position::Bottom,
            margins: Margins {
                bottom: 6,
                ..Margins::default()
            },
            autohide_mode: AutoHideMode::Never,
            ..DockConfig::default()
        };

        cfg.exclusive_zone = ExclusiveZone::Off;
        assert_eq!(compute_exclusive_zone(&cfg, 65), 0);

        cfg.exclusive_zone = ExclusiveZone::Fixed(42);
        assert_eq!(compute_exclusive_zone(&cfg, 65), 42);

        cfg.exclusive_zone = ExclusiveZone::Auto;
        assert_eq!(compute_exclusive_zone(&cfg, 65), 71);

        cfg.position = Position::Left;
        cfg.margins.left = 10;
        assert_eq!(compute_exclusive_zone(&cfg, 65), 75);

        cfg.autohide_mode = AutoHideMode::Always;
        assert_eq!(compute_exclusive_zone(&cfg, 65), 0);
        cfg.autohide_mode = AutoHideMode::Dodge;
        cfg.exclusive_zone = ExclusiveZone::Fixed(42);
        assert_eq!(compute_exclusive_zone(&cfg, 65), 0);
    }

    #[test]
    fn map_layer_variants() {
        assert_eq!(map_layer(ConfigLayer::Background), Layer::Background);
        assert_eq!(map_layer(ConfigLayer::Bottom), Layer::Bottom);
        assert_eq!(map_layer(ConfigLayer::Top), Layer::Top);
        assert_eq!(map_layer(ConfigLayer::Overlay), Layer::Overlay);
    }
}
