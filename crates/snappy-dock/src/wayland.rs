//! SCTK `wlr-layer-shell` Wayland dock surface management, fractional HiDPI
//! (`wp_fractional_scale_v1` + `wp_viewporter`), VSync `wl_surface.frame` pacing,
//! dynamic `wl_surface.set_input_region`, and `ContractDelay` pointer timers.

use std::collections::HashMap;
use std::time::Duration;

use calloop::timer::{TimeoutAction, Timer};
use calloop::{LoopHandle, RegistrationToken};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, Region},
    delegate_compositor, delegate_keyboard, delegate_layer, delegate_output, delegate_pointer,
    delegate_registry, delegate_seat, delegate_shm, delegate_xdg_popup, delegate_xdg_shell,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers},
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
    },
    shell::{
        WaylandSurface,
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure, SurfaceKind,
        },
        xdg::{
            XdgPositioner, XdgShell,
            popup::{Popup, PopupConfigure, PopupHandler},
            window::{Window, WindowConfigure, WindowHandler},
        },
    },
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use snappy_core::config::{
    Alignment, DockConfig, ExclusiveZone, Layer as ConfigLayer, Margins, Position,
};
use snappy_core::state::Rect;
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
    globals::registry_queue_init,
    protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
};
use wayland_protocols::{
    wp::{
        fractional_scale::v1::client::{
            wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
            wp_fractional_scale_v1::{self, WpFractionalScaleV1},
        },
        viewporter::client::{
            wp_viewport::{self, WpViewport},
            wp_viewporter::WpViewporter,
        },
    },
    xdg::shell::client::xdg_positioner,
};

use crate::menu::POPUP_EDGE_GAP;
use crate::snappy::PointerAction;

/// Linux evdev code for the primary (left) mouse button.
const BTN_LEFT: u32 = 0x110;
/// Linux evdev code for the secondary (right) mouse button.
const BTN_RIGHT: u32 = 0x111;
/// Delay (ms) before showing the hover tooltip popup.
const TOOLTIP_DELAY_MS: u64 = 300;

/// Layer-shell namespace advertised to the compositor.
const LAYER_NAMESPACE: &str = "snappy-dock";

/// Geometry metrics returned by [`DockView::surface_metrics`] for a dock surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SurfaceMetrics {
    pub surface_width: u32,
    pub surface_height: u32,
    pub pill_rect: Rect,
    pub input_rect: Rect,
    pub cross_axis_thickness: u32,
}

/// Anchor and size specification for opening or repositioning an `xdg_popup`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PopupLaunch {
    pub anchor_rect: Rect,
    pub logical_size: (u32, u32),
}

/// Result of right-clicking on the dock surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RightClickOutcome {
    Ignore,
    CloseMenu(PointerAction),
    OpenMenu {
        launch: PopupLaunch,
        action: PointerAction,
    },
}

/// Result of clicking inside the active context menu popup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuClickOutcome {
    None,
    Redraw(PopupLaunch),
    Close { redraw_all: bool },
}

/// Result of syncing an open context menu against updated WM state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuSyncOutcome {
    Unchanged,
    Redraw(PopupLaunch),
    Close,
}

/// View abstraction bridging Wayland surface lifecycle/input with dock layout & rendering.
pub trait DockView {
    fn config(&self) -> &DockConfig;
    fn surface_metrics(
        &self,
        output_name: &str,
        configured_size: Option<(u32, u32)>,
    ) -> SurfaceMetrics;
    fn step_animation(
        &mut self,
        output_name: &str,
        configured_size: Option<(u32, u32)>,
        dt_secs: f64,
    ) -> bool;
    fn render_surface(
        &mut self,
        output_name: &str,
        configured_size: Option<(u32, u32)>,
        scale: f64,
        buf: &mut [u8],
        width_px: u32,
        height_px: u32,
    );
    fn on_pointer_motion(
        &mut self,
        output_name: &str,
        configured_size: Option<(u32, u32)>,
        x: f64,
        y: f64,
    ) -> PointerAction;
    fn on_pointer_leave(
        &mut self,
        output_name: &str,
        configured_size: Option<(u32, u32)>,
    ) -> PointerAction;
    fn on_contract_timeout(
        &mut self,
        output_name: &str,
        configured_size: Option<(u32, u32)>,
    ) -> PointerAction;
    fn on_hide_timeout(
        &mut self,
        output_name: &str,
        configured_size: Option<(u32, u32)>,
    ) -> PointerAction;
    fn on_output_added(&mut self, output_name: &str) -> PointerAction;
    fn on_pointer_left_click(
        &mut self,
        output_name: &str,
        configured_size: Option<(u32, u32)>,
        x: f64,
        y: f64,
    );
    fn on_output_scale_changed(&mut self, output_name: &str, scale: f64);

    fn hovered_tooltip_target(&mut self, output_name: &str) -> Option<(usize, PopupLaunch)>;
    fn render_tooltip_popup(
        &mut self,
        output_name: &str,
        scale: f64,
        buf: &mut [u8],
        width_px: u32,
        height_px: u32,
    );
    fn on_pointer_right_click(
        &mut self,
        output_name: &str,
        configured_size: Option<(u32, u32)>,
        x: f64,
        y: f64,
    ) -> RightClickOutcome;
    fn close_context_menu(&mut self) -> Option<(String, PointerAction)>;
    fn sync_context_menu(&mut self) -> MenuSyncOutcome;
    fn on_menu_pointer_motion(&mut self, x: f64, y: f64) -> bool;
    fn on_menu_pointer_leave(&mut self) -> bool;
    fn on_menu_scroll(&mut self, delta_y: f64) -> bool;
    fn on_menu_left_click(&mut self, x: f64, y: f64) -> MenuClickOutcome;
    fn render_menu_popup(
        &mut self,
        scale: f64,
        buf: &mut [u8],
        width_px: u32,
        height_px: u32,
    );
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
    positioner.set_size(
        logical_size.0.max(1) as i32,
        logical_size.1.max(1) as i32,
    );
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

/// Computes `(phys_w, phys_h, effective_scale, use_viewport)` for buffer allocation.
pub fn compute_physical_buffer_size(
    logical_w: u32,
    logical_h: u32,
    fractional_scale: Option<f64>,
    has_viewport: bool,
    int_scale: i32,
) -> (u32, u32, f64, bool) {
    let lw = logical_w.max(1);
    let lh = logical_h.max(1);
    if has_viewport
        && let Some(frac) = fractional_scale
        && frac.is_finite()
        && frac > 0.0
    {
        let s = frac.max(0.5);
        let pw = ((lw as f64) * s).round().max(1.0) as u32;
        let ph = ((lh as f64) * s).round().max(1.0) as u32;
        return (pw, ph, s, true);
    }
    let iscale = int_scale.max(1) as u32;
    (
        lw.saturating_mul(iscale),
        lh.saturating_mul(iscale),
        iscale as f64,
        false,
    )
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

struct OutputDockSurface {
    output: wl_output::WlOutput,
    output_name: String,
    scale_factor: i32,
    fractional_scale: Option<f64>,
    viewport: Option<WpViewport>,
    fractional_scale_obj: Option<WpFractionalScaleV1>,
    layer: LayerSurface,
    pool: SlotPool,
    configured: bool,
    configured_size: Option<(u32, u32)>,
    requested_size: (u32, u32),
    frame_pending: bool,
    dirty: bool,
    last_frame_time_ms: Option<u32>,
    last_input_rect: Option<Rect>,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutputTimerKind {
    Contract,
    Hide,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PopupContentKind {
    Tooltip,
    ContextMenu,
}

struct ActivePopup {
    kind: PopupContentKind,
    output_name: String,
    popup: Popup,
    pool: SlotPool,
    viewport: Option<WpViewport>,
    fractional_scale_obj: Option<WpFractionalScaleV1>,
    fractional_scale: Option<f64>,
    scale_factor: i32,
    logical_size: (u32, u32),
    anchor_rect: Rect,
    configured: bool,
    reposition_token: u32,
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

/// Multi-output SCTK Wayland dock client driving a [`DockView`].
pub struct WaylandDock<V> {
    view: V,
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    compositor_state: CompositorState,
    layer_shell: LayerShell,
    xdg_shell: XdgShell,
    shm: Shm,
    viewporter: Option<WpViewporter>,
    fractional_scale_mgr: Option<WpFractionalScaleManagerV1>,
    surfaces: Vec<OutputDockSurface>,
    pointers: Vec<(wl_seat::WlSeat, wl_pointer::WlPointer)>,
    keyboards: Vec<(wl_seat::WlSeat, wl_keyboard::WlKeyboard)>,
    pointer_surface: Option<wl_surface::WlSurface>,
    pointer_pos: (f64, f64),
    pressed_surface: Option<wl_surface::WlSurface>,
    tooltip_popup: Option<ActivePopup>,
    menu_popup: Option<ActivePopup>,
    tooltip_timer: Option<RegistrationToken>,
    tooltip_pending_item: Option<(String, usize)>,
    loop_handle: Option<LoopHandle<'static, Self>>,
    contract_timers: HashMap<String, RegistrationToken>,
    hide_timers: HashMap<String, RegistrationToken>,
    qh: QueueHandle<Self>,
    exit: bool,
}

impl<V: DockView + 'static> WaylandDock<V> {
    /// Connects to the Wayland compositor, binds required + optional HiDPI globals,
    /// and performs an initial roundtrip to discover outputs and seat capabilities.
    pub fn connect(view: V) -> Result<(Connection, EventQueue<Self>, Self), String> {
        let conn = Connection::connect_to_env()
            .map_err(|err| format!("Failed to connect to Wayland display: {err}"))?;
        let (globals, mut event_queue) = registry_queue_init::<Self>(&conn)
            .map_err(|err| format!("Failed to initialize Wayland registry: {err}"))?;
        let qh = event_queue.handle();

        let compositor_state = CompositorState::bind(&globals, &qh)
            .map_err(|err| format!("wl_compositor is unavailable: {err}"))?;
        let layer_shell = LayerShell::bind(&globals, &qh)
            .map_err(|err| format!("zwlr_layer_shell_v1 is unavailable: {err}"))?;
        let xdg_shell = XdgShell::bind(&globals, &qh)
            .map_err(|err| format!("xdg_wm_base is unavailable: {err}"))?;
        let shm = Shm::bind(&globals, &qh).map_err(|err| format!("wl_shm is unavailable: {err}"))?;

        let viewporter = globals.bind::<WpViewporter, _, _>(&qh, 1..=1, ()).ok();
        let fractional_scale_mgr = globals
            .bind::<WpFractionalScaleManagerV1, _, _>(&qh, 1..=1, ())
            .ok();
        tracing::info!(
            has_viewporter = viewporter.is_some(),
            has_fractional_scale = fractional_scale_mgr.is_some(),
            "Bound optional HiDPI protocols"
        );

        let output_state = OutputState::new(&globals, &qh);
        let seat_state = SeatState::new(&globals, &qh);
        let registry_state = RegistryState::new(&globals);

        let mut dock = Self {
            view,
            registry_state,
            seat_state,
            output_state,
            compositor_state,
            layer_shell,
            xdg_shell,
            shm,
            viewporter,
            fractional_scale_mgr,
            surfaces: Vec::new(),
            pointers: Vec::new(),
            keyboards: Vec::new(),
            pointer_surface: None,
            pointer_pos: (0.0, 0.0),
            pressed_surface: None,
            tooltip_popup: None,
            menu_popup: None,
            tooltip_timer: None,
            tooltip_pending_item: None,
            loop_handle: None,
            contract_timers: HashMap::new(),
            hide_timers: HashMap::new(),
            qh,
            exit: false,
        };

        event_queue
            .roundtrip(&mut dock)
            .map_err(|err| format!("Initial Wayland roundtrip failed: {err}"))?;

        let outputs: Vec<wl_output::WlOutput> = dock.output_state.outputs().collect();
        for output in outputs {
            dock.create_surface_for_output(output);
        }

        Ok((conn, event_queue, dock))
    }

    /// Attaches the `calloop` handle used to schedule one-shot delay timers and initializes
    /// startup AutoHide actions for any surfaces created during [`Self::connect`].
    pub fn set_loop_handle(&mut self, handle: LoopHandle<'static, Self>) {
        self.loop_handle = Some(handle);
        for idx in 0..self.surfaces.len() {
            let name = self.surfaces[idx].output_name.clone();
            let action = self.view.on_output_added(&name);
            self.apply_pointer_action(idx, &name, action);
        }
    }

    /// Returns the names of currently active dock output surfaces.
    pub fn output_names(&self) -> Vec<String> {
        self.surfaces
            .iter()
            .map(|s| s.output_name.clone())
            .collect()
    }

    /// Applies an external [`PointerAction`] (e.g., from AutoHide/Dodge state changes) to `output_name`.
    pub fn apply_output_action(&mut self, output_name: &str, action: PointerAction) {
        if let Some(idx) = self
            .surfaces
            .iter()
            .position(|s| s.output_name == output_name)
        {
            self.apply_pointer_action(idx, output_name, action);
        }
    }

    /// Returns a shared reference to the underlying [`DockView`].
    pub fn view(&self) -> &V {
        &self.view
    }

    /// Returns a mutable reference to the underlying [`DockView`].
    pub fn view_mut(&mut self) -> &mut V {
        &mut self.view
    }

    /// Returns `true` when the Wayland layer surface(s) have closed or exit was requested.
    pub fn should_exit(&self) -> bool {
        self.exit
    }

    /// Marks the dock for clean shutdown.
    pub fn request_exit(&mut self) {
        self.exit = true;
    }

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
            self.surfaces[idx].requested_size = new_requested;
            self.surfaces[idx].last_input_rect = None;

            if self.surfaces[idx].configured {
                self.schedule_draw(idx);
            } else {
                self.surfaces[idx].layer.commit();
            }
        }
    }

    fn resolve_output_info(&self, output: &wl_output::WlOutput) -> (String, i32) {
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

    fn create_surface_for_output(&mut self, output: wl_output::WlOutput) {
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

        tracing::info!(
            "Created layer surface for output {output_name} (scale={scale_factor}, size={requested_size:?})"
        );

        self.surfaces.push(OutputDockSurface {
            output,
            output_name: output_name.clone(),
            scale_factor,
            fractional_scale: None,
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
            .on_output_scale_changed(&output_name, scale_factor as f64);
        if self.loop_handle.is_some() {
            let idx = self.surfaces.len().saturating_sub(1);
            let action = self.view.on_output_added(&output_name);
            self.apply_pointer_action(idx, &output_name, action);
        }
    }

    fn schedule_draw(&mut self, idx: usize) {
        if idx >= self.surfaces.len() {
            return;
        }
        self.surfaces[idx].dirty = true;
        if self.surfaces[idx].configured && !self.surfaces[idx].frame_pending {
            self.render_and_commit(idx, Some(1.0 / 120.0));
        }
    }

    fn render_and_commit(&mut self, idx: usize, dt_opt: Option<f64>) {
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

        if still_animating || self.surfaces[idx].dirty {
            wl_surface.frame(&self.qh, wl_surface.clone());
            self.surfaces[idx].frame_pending = true;
        } else {
            self.surfaces[idx].frame_pending = false;
            self.surfaces[idx].last_frame_time_ms = None;
        }

        if let Err(err) = buffer.attach_to(&wl_surface) {
            tracing::error!("Failed to attach wl_buffer on {output_name}: {err}");
            return;
        }
        wl_surface.damage_buffer(0, 0, w_i32, h_i32);
        self.surfaces[idx].layer.commit();
    }

    fn apply_pointer_action(&mut self, idx: usize, output_name: &str, action: PointerAction) {
        if action.cancel_contract {
            self.cancel_output_timer(OutputTimerKind::Contract, output_name);
        }
        if action.cancel_hide {
            self.cancel_output_timer(OutputTimerKind::Hide, output_name);
        }

        if let Some(delay_ms) = action.schedule_contract_ms {
            self.schedule_output_timer(OutputTimerKind::Contract, idx, output_name, delay_ms);
        }
        if let Some(delay_ms) = action.schedule_hide_ms {
            self.schedule_output_timer(OutputTimerKind::Hide, idx, output_name, delay_ms);
        }

        if action.needs_redraw {
            self.schedule_draw(idx);
        }
    }

    fn timer_map_mut(
        &mut self,
        kind: OutputTimerKind,
    ) -> &mut HashMap<String, RegistrationToken> {
        match kind {
            OutputTimerKind::Contract => &mut self.contract_timers,
            OutputTimerKind::Hide => &mut self.hide_timers,
        }
    }

    fn dispatch_timer_timeout(
        &mut self,
        kind: OutputTimerKind,
        output_name: &str,
        configured_size: Option<(u32, u32)>,
    ) -> PointerAction {
        match kind {
            OutputTimerKind::Contract => self.view.on_contract_timeout(output_name, configured_size),
            OutputTimerKind::Hide => self.view.on_hide_timeout(output_name, configured_size),
        }
    }

    fn schedule_output_timer(
        &mut self,
        kind: OutputTimerKind,
        idx: usize,
        output_name: &str,
        delay_ms: u32,
    ) {
        self.cancel_output_timer(kind, output_name);
        if delay_ms == 0 || self.loop_handle.is_none() {
            let configured_size = self.surfaces.get(idx).and_then(|s| s.configured_size);
            let mut follow_up = self.dispatch_timer_timeout(kind, output_name, configured_size);
            // Prevent re-scheduling the same timer kind on immediate 0ms fallback.
            match kind {
                OutputTimerKind::Contract => follow_up.schedule_contract_ms = None,
                OutputTimerKind::Hide => follow_up.schedule_hide_ms = None,
            }
            self.apply_pointer_action(idx, output_name, follow_up);
            return;
        }

        let Some(ref handle) = self.loop_handle else {
            return;
        };
        let name = output_name.to_string();
        let timer = Timer::from_duration(Duration::from_millis(delay_ms as u64));
        match handle.insert_source(timer, move |_, _, dock| {
            dock.timer_map_mut(kind).remove(&name);
            let configured_size = dock
                .surfaces
                .iter()
                .find(|s| s.output_name == name)
                .and_then(|s| s.configured_size);
            let follow_up = dock.dispatch_timer_timeout(kind, &name, configured_size);
            dock.apply_output_action(&name, follow_up);
            TimeoutAction::Drop
        }) {
            Ok(token) => {
                self.timer_map_mut(kind)
                    .insert(output_name.to_string(), token);
            }
            Err(err) => {
                tracing::warn!("Failed to schedule {kind:?} timer: {err}");
            }
        }
    }

    fn cancel_output_timer(&mut self, kind: OutputTimerKind, output_name: &str) {
        let token = self.timer_map_mut(kind).remove(output_name);
        if let Some(token) = token
            && let Some(ref handle) = self.loop_handle
        {
            handle.remove(token);
        }
    }

    fn cancel_output_timers_for(&mut self, output_name: &str) {
        self.cancel_output_timer(OutputTimerKind::Contract, output_name);
        self.cancel_output_timer(OutputTimerKind::Hide, output_name);
    }

    fn cancel_all_timers(&mut self) {
        if let Some(ref handle) = self.loop_handle {
            for (_, token) in self.contract_timers.drain() {
                handle.remove(token);
            }
            for (_, token) in self.hide_timers.drain() {
                handle.remove(token);
            }
        } else {
            self.contract_timers.clear();
            self.hide_timers.clear();
        }
    }

    fn surface_index_for_wl(&self, surface: &wl_surface::WlSurface) -> Option<usize> {
        self.surfaces
            .iter()
            .position(|s| s.layer.wl_surface() == surface)
    }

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

    fn cancel_tooltip_timer_and_hide(&mut self) {
        if let Some(tok) = self.tooltip_timer.take()
            && let Some(ref handle) = self.loop_handle
        {
            handle.remove(tok);
        }
        self.tooltip_pending_item = None;
        self.tooltip_popup = None;
    }

    fn schedule_tooltip_check(&mut self, output_name: &str) {
        if self.menu_popup.is_some() {
            self.cancel_tooltip_timer_and_hide();
            return;
        }

        let target = self.view.hovered_tooltip_target(output_name);
        let Some((item_idx, _)) = target else {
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

    fn open_popup(
        &mut self,
        kind: PopupContentKind,
        output_name: &str,
        launch: PopupLaunch,
        grab: Option<(&wl_seat::WlSeat, u32)>,
    ) {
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
                return;
            }
        };

        // Associate popup with the parent layer surface BEFORE initial wl_surface.commit()!
        match parent_surface.layer.kind() {
            SurfaceKind::Wlr(wlr_layer) => wlr_layer.get_popup(popup.xdg_popup()),
            _ => {
                tracing::warn!("Unsupported layer surface kind for get_popup");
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

    fn close_menu_popup(&mut self) {
        let had_popup = self.menu_popup.take().is_some();
        if had_popup {
            self.prune_stale_pointer_surfaces();
        }
        if let Some((out_name, action)) = self.view.close_context_menu()
            && let Some(idx) = self.surfaces.iter().position(|s| s.output_name == out_name)
        {
            self.apply_pointer_action(idx, &out_name, action);
        }
    }

    fn reposition_or_redraw_menu(&mut self, launch: PopupLaunch) {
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

    fn render_active_popup(&mut self, kind: PopupContentKind) {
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

        let (buffer, canvas) = match active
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

    fn is_live_surface(&self, surface: &wl_surface::WlSurface) -> bool {
        self.surface_index_for_wl(surface).is_some()
            || self
                .menu_popup
                .as_ref()
                .is_some_and(|p| p.popup.wl_surface() == surface)
    }

    fn release_seat_pointers(&mut self, seat: &wl_seat::WlSeat) {
        self.pointers.retain(|(s, pointer)| {
            if s == seat {
                pointer.release();
                false
            } else {
                true
            }
        });
    }

    fn release_seat_keyboards(&mut self, seat: &wl_seat::WlSeat) {
        self.keyboards.retain(|(s, keyboard)| {
            if s == seat {
                keyboard.release();
                false
            } else {
                true
            }
        });
    }

    fn prune_stale_pointer_surfaces(&mut self) {
        if let Some(ref ps) = self.pointer_surface
            && !self.is_live_surface(ps)
        {
            self.pointer_surface = None;
        }
        if let Some(ref ps) = self.pressed_surface
            && !self.is_live_surface(ps)
        {
            self.pressed_surface = None;
        }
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
        let dt = match self.surfaces[idx].last_frame_time_ms {
            Some(prev) => (time.wrapping_sub(prev) as f64 / 1000.0).clamp(1.0 / 500.0, 0.05),
            None => 1.0 / 120.0,
        };
        self.surfaces[idx].last_frame_time_ms = Some(time);
        self.render_and_commit(idx, Some(dt));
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
        self.surfaces[idx].output_name = new_name.clone();
        if self.surfaces[idx].scale_factor != new_scale {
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
        let removed_names: Vec<String> = self
            .surfaces
            .iter()
            .filter(|s| s.output == output)
            .map(|s| s.output_name.clone())
            .collect();
        self.surfaces.retain(|s| s.output != output);
        for name in &removed_names {
            self.cancel_output_timers_for(name);
            if self
                .tooltip_popup
                .as_ref()
                .is_some_and(|p| &p.output_name == name)
            {
                self.cancel_tooltip_timer_and_hide();
            }
            if self
                .menu_popup
                .as_ref()
                .is_some_and(|p| &p.output_name == name)
            {
                self.close_menu_popup();
            }
        }
        self.prune_stale_pointer_surfaces();
    }
}

impl<V: DockView + 'static> LayerShellHandler for WaylandDock<V> {
    fn closed(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, layer: &LayerSurface) {
        let removed_names: Vec<String> = self
            .surfaces
            .iter()
            .filter(|s| &s.layer == layer)
            .map(|s| s.output_name.clone())
            .collect();
        self.surfaces.retain(|s| &s.layer != layer);
        for name in &removed_names {
            self.cancel_output_timers_for(name);
            if self
                .tooltip_popup
                .as_ref()
                .is_some_and(|p| &p.output_name == name)
            {
                self.cancel_tooltip_timer_and_hide();
            }
            if self
                .menu_popup
                .as_ref()
                .is_some_and(|p| &p.output_name == name)
            {
                self.close_menu_popup();
            }
        }
        self.prune_stale_pointer_surfaces();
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
        self.surfaces[idx].configured = true;
        self.surfaces[idx].configured_size = new_size;
        self.surfaces[idx].last_input_rect = None;
        self.schedule_draw(idx);
    }
}

impl<V: DockView + 'static> SeatHandler for WaylandDock<V> {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }

    fn new_seat(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _seat: wl_seat::WlSeat) {}

    fn new_capability(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer && !self.pointers.iter().any(|(s, _)| s == &seat) {
            match self.seat_state.get_pointer(qh, &seat) {
                Ok(pointer) => self.pointers.push((seat.clone(), pointer)),
                Err(err) => tracing::warn!("Failed to create wl_pointer for seat: {err}"),
            }
        }
        if capability == Capability::Keyboard && !self.keyboards.iter().any(|(s, _)| s == &seat) {
            match self.seat_state.get_keyboard(qh, &seat, None) {
                Ok(keyboard) => self.keyboards.push((seat, keyboard)),
                Err(err) => tracing::warn!("Failed to create wl_keyboard for seat: {err}"),
            }
        }
    }

    fn remove_capability(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer {
            self.release_seat_pointers(&seat);
        } else if capability == Capability::Keyboard {
            self.release_seat_keyboards(&seat);
        }
    }

    fn remove_seat(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        self.release_seat_pointers(&seat);
        self.release_seat_keyboards(&seat);
    }
}

impl<V: DockView + 'static> PointerHandler for WaylandDock<V> {
    fn pointer_frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        pointer: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        let pointer_seat = self
            .pointers
            .iter()
            .find(|(_, p)| p == pointer)
            .map(|(s, _)| s.clone());

        for event in events {
            if self
                .menu_popup
                .as_ref()
                .is_some_and(|p| p.popup.wl_surface() == &event.surface)
            {
                match event.kind {
                    PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                        self.pointer_surface = Some(event.surface.clone());
                        self.pointer_pos = event.position;
                        if self.view.on_menu_pointer_motion(event.position.0, event.position.1) {
                            self.render_active_popup(PopupContentKind::ContextMenu);
                        }
                    }
                    PointerEventKind::Leave { .. } => {
                        if self.pointer_surface.as_ref() == Some(&event.surface) {
                            self.pointer_surface = None;
                        }
                        if self.pressed_surface.as_ref() == Some(&event.surface) {
                            self.pressed_surface = None;
                        }
                        if self.view.on_menu_pointer_leave() {
                            self.render_active_popup(PopupContentKind::ContextMenu);
                        }
                    }
                    PointerEventKind::Press { button, .. } if button == BTN_LEFT => {
                        self.pointer_surface = Some(event.surface.clone());
                        self.pointer_pos = event.position;
                        self.pressed_surface = Some(event.surface.clone());
                    }
                    PointerEventKind::Release { button, .. } if button == BTN_LEFT => {
                        let was_pressed_here =
                            self.pressed_surface.take().as_ref() == Some(&event.surface);
                        let still_over = self.pointer_surface.as_ref() == Some(&event.surface);
                        if was_pressed_here && still_over {
                            match self
                                .view
                                .on_menu_left_click(event.position.0, event.position.1)
                            {
                                MenuClickOutcome::None => {}
                                MenuClickOutcome::Redraw(launch) => {
                                    self.reposition_or_redraw_menu(launch);
                                }
                                MenuClickOutcome::Close { redraw_all } => {
                                    self.close_menu_popup();
                                    if redraw_all {
                                        self.redraw_all();
                                    }
                                }
                            }
                        }
                    }
                    PointerEventKind::Axis { vertical, .. } => {
                        let delta_px = if vertical.discrete != 0 {
                            vertical.discrete as f64 * 18.0
                        } else if vertical.value120 != 0 {
                            (vertical.value120 as f64 / 120.0) * 24.0
                        } else {
                            vertical.absolute * 1.5
                        };
                        if delta_px.abs() > f64::EPSILON && self.view.on_menu_scroll(delta_px) {
                            self.render_active_popup(PopupContentKind::ContextMenu);
                        }
                    }
                    _ => {}
                }
                continue;
            }

            let Some(idx) = self.surface_index_for_wl(&event.surface) else {
                continue;
            };
            let output_name = self.surfaces[idx].output_name.clone();
            let configured_size = self.surfaces[idx].configured_size;

            match event.kind {
                PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                    self.pointer_surface = Some(event.surface.clone());
                    self.pointer_pos = event.position;
                    let action = self.view.on_pointer_motion(
                        &output_name,
                        configured_size,
                        event.position.0,
                        event.position.1,
                    );
                    self.apply_pointer_action(idx, &output_name, action);
                    self.schedule_tooltip_check(&output_name);
                }
                PointerEventKind::Leave { .. } => {
                    if self.pointer_surface.as_ref() == Some(&event.surface) {
                        self.pointer_surface = None;
                    }
                    if self.pressed_surface.as_ref() == Some(&event.surface) {
                        self.pressed_surface = None;
                    }
                    self.cancel_tooltip_timer_and_hide();
                    let action = self.view.on_pointer_leave(&output_name, configured_size);
                    self.apply_pointer_action(idx, &output_name, action);
                }
                PointerEventKind::Press { button, .. } if button == BTN_LEFT => {
                    self.cancel_tooltip_timer_and_hide();
                    self.pointer_surface = Some(event.surface.clone());
                    self.pointer_pos = event.position;
                    self.pressed_surface = Some(event.surface.clone());
                }
                PointerEventKind::Release { button, .. } if button == BTN_LEFT => {
                    let was_pressed_here =
                        self.pressed_surface.take().as_ref() == Some(&event.surface);
                    let still_over = self.pointer_surface.as_ref() == Some(&event.surface);
                    if was_pressed_here && still_over {
                        self.close_menu_popup();
                        self.pointer_pos = event.position;
                        self.view.on_pointer_left_click(
                            &output_name,
                            configured_size,
                            self.pointer_pos.0,
                            self.pointer_pos.1,
                        );
                    }
                }
                PointerEventKind::Press { button, serial, .. } if button == BTN_RIGHT => {
                    self.cancel_tooltip_timer_and_hide();
                    self.pointer_surface = Some(event.surface.clone());
                    self.pointer_pos = event.position;
                    match self.view.on_pointer_right_click(
                        &output_name,
                        configured_size,
                        event.position.0,
                        event.position.1,
                    ) {
                        RightClickOutcome::Ignore => {}
                        RightClickOutcome::CloseMenu(action) => {
                            self.menu_popup = None;
                            self.apply_pointer_action(idx, &output_name, action);
                        }
                        RightClickOutcome::OpenMenu { launch, action } => {
                            self.menu_popup = None;
                            self.apply_pointer_action(idx, &output_name, action);
                            let grab = pointer_seat.as_ref().map(|s| (s, serial));
                            self.open_popup(
                                PopupContentKind::ContextMenu,
                                &output_name,
                                launch,
                                grab,
                            );
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

impl<V: DockView + 'static> KeyboardHandler for WaylandDock<V> {
    fn enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _surface: &wl_surface::WlSurface,
        _serial: u32,
        _raw: &[u32],
        _keysyms: &[Keysym],
    ) {
    }

    fn leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _surface: &wl_surface::WlSurface,
        _serial: u32,
    ) {
    }

    fn press_key(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _serial: u32,
        event: KeyEvent,
    ) {
        if event.keysym == Keysym::Escape && self.menu_popup.is_some() {
            self.close_menu_popup();
        }
    }

    fn release_key(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _serial: u32,
        _event: KeyEvent,
    ) {
    }

    fn repeat_key(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _serial: u32,
        _event: KeyEvent,
    ) {
    }

    fn update_modifiers(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _serial: u32,
        _modifiers: Modifiers,
        _raw_modifiers: RawModifiers,
        _layout: u32,
    ) {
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

impl<V: DockView + 'static> Dispatch<WpViewporter, ()> for WaylandDock<V> {
    fn event(
        _: &mut Self,
        _: &WpViewporter,
        _: <WpViewporter as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl<V: DockView + 'static> Dispatch<WpViewport, ()> for WaylandDock<V> {
    fn event(
        _: &mut Self,
        _: &WpViewport,
        _: wp_viewport::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl<V: DockView + 'static> Dispatch<WpFractionalScaleManagerV1, ()> for WaylandDock<V> {
    fn event(
        _: &mut Self,
        _: &WpFractionalScaleManagerV1,
        _: <WpFractionalScaleManagerV1 as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl<V: DockView + 'static> Dispatch<WpFractionalScaleV1, wl_surface::WlSurface> for WaylandDock<V> {
    fn event(
        state: &mut Self,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        surface: &wl_surface::WlSurface,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            let frac = (scale.max(60) as f64) / 120.0;
            if let Some(ref mut active) = state.tooltip_popup
                && active.popup.wl_surface() == surface
            {
                let changed = active
                    .fractional_scale
                    .is_none_or(|prev| (prev - frac).abs() > 1e-4);
                if changed {
                    active.fractional_scale = Some(frac);
                    if active.configured {
                        state.render_active_popup(PopupContentKind::Tooltip);
                    }
                }
                return;
            }
            if let Some(ref mut active) = state.menu_popup
                && active.popup.wl_surface() == surface
            {
                let changed = active
                    .fractional_scale
                    .is_none_or(|prev| (prev - frac).abs() > 1e-4);
                if changed {
                    active.fractional_scale = Some(frac);
                    if active.configured {
                        state.render_active_popup(PopupContentKind::ContextMenu);
                    }
                }
                return;
            }
            let Some(idx) = state.surface_index_for_wl(surface) else {
                return;
            };
            let changed = state.surfaces[idx]
                .fractional_scale
                .is_none_or(|prev| (prev - frac).abs() > 1e-4);
            if changed {
                state.surfaces[idx].fractional_scale = Some(frac);
                let name = state.surfaces[idx].output_name.clone();
                tracing::debug!(
                    output = name,
                    scale_120 = scale,
                    fractional_scale = frac,
                    "Updated wp_fractional_scale_v1"
                );
                state.view.on_output_scale_changed(&name, frac);
                if state.surfaces[idx].configured {
                    state.schedule_draw(idx);
                }
            }
        }
    }
}

delegate_compositor!(@<V: DockView + 'static> WaylandDock<V>);
delegate_output!(@<V: DockView + 'static> WaylandDock<V>);
delegate_shm!(@<V: DockView + 'static> WaylandDock<V>);
delegate_seat!(@<V: DockView + 'static> WaylandDock<V>);
delegate_pointer!(@<V: DockView + 'static> WaylandDock<V>);
delegate_keyboard!(@<V: DockView + 'static> WaylandDock<V>);
delegate_layer!(@<V: DockView + 'static> WaylandDock<V>);
delegate_xdg_shell!(@<V: DockView + 'static> WaylandDock<V>);
delegate_xdg_popup!(@<V: DockView + 'static> WaylandDock<V>);
delegate_registry!(@<V: DockView + 'static> WaylandDock<V>);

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

        // When AutoHide is enabled, the primary anchored edge margin is 0 while main-axis alignment
        // margins remain intact.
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

    #[test]
    fn fractional_physical_buffer_sizing_with_and_without_viewport() {
        // 1.20x fractional scale with wp_viewport
        let (w, h, s, vp) = compute_physical_buffer_size(500, 100, Some(1.20), true, 2);
        assert_eq!((w, h, vp), (600, 120, true));
        assert!((s - 1.20).abs() < 1e-9);

        // 1.50x fractional scale
        let (w, h, s, vp) = compute_physical_buffer_size(501, 101, Some(1.50), true, 2);
        assert_eq!((w, h, vp), (752, 152, true));
        assert!((s - 1.50).abs() < 1e-9);

        // 2.00x fractional scale
        let (w, h, s, vp) = compute_physical_buffer_size(500, 100, Some(2.00), true, 2);
        assert_eq!((w, h, vp), (1000, 200, true));
        assert!((s - 2.00).abs() < 1e-9);

        // No viewport or no fractional scale -> integer fallback
        let (w, h, s, vp) = compute_physical_buffer_size(500, 100, Some(1.25), false, 2);
        assert_eq!((w, h, vp), (1000, 200, false));
        assert_eq!(s, 2.0);

        let (w, h, s, vp) = compute_physical_buffer_size(500, 100, None, true, 2);
        assert_eq!((w, h, vp), (1000, 200, false));
        assert_eq!(s, 2.0);
    }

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
