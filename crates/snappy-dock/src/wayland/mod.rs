//! SCTK `wlr-layer-shell` Wayland dock surface management, fractional HiDPI
//! (`wp_fractional_scale_v1` + `wp_viewporter`), VSync `wl_surface.frame` pacing,
//! dynamic `wl_surface.set_input_region`, hover tooltips, and grabbed 3-page context menus.

mod hidpi;
mod input;
mod popup;
mod surface;

use std::collections::HashMap;

use calloop::{LoopHandle, RegistrationToken};
use smithay_client_toolkit::{
    compositor::CompositorState,
    delegate_compositor, delegate_keyboard, delegate_layer, delegate_output, delegate_pointer,
    delegate_registry, delegate_seat, delegate_shm, delegate_xdg_popup, delegate_xdg_shell,
    output::OutputState,
    registry::RegistryState,
    seat::SeatState,
    shell::{wlr_layer::LayerShell, xdg::XdgShell},
    shm::Shm,
};
use snappy_core::config::DockConfig;
use snappy_core::state::Rect;
use wayland_client::{
    Connection, EventQueue, QueueHandle,
    globals::registry_queue_init,
    protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_surface},
};
use wayland_protocols::wp::{
    fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
    viewporter::client::wp_viewporter::WpViewporter,
};

use crate::snappy::PointerAction;

use popup::ActivePopup;
use surface::OutputDockSurface;

pub use hidpi::compute_physical_buffer_size;
pub use popup::popup_positioner_params;
pub use surface::{
    compute_exclusive_zone, compute_frame_dt, compute_layer_anchor, compute_layer_margins,
    map_layer,
};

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
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RightClickOutcome {
    Ignore,
    CloseMenu(Vec<(String, PointerAction)>),
    OpenMenu {
        launch: PopupLaunch,
        actions: Vec<(String, PointerAction)>,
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
    fn on_hide_timeout(
        &mut self,
        output_name: &str,
        configured_size: Option<(u32, u32)>,
    ) -> PointerAction;
    fn on_output_added(&mut self, output_name: &str) -> PointerAction;
    fn on_output_removed(&mut self, _output_name: &str) {}
    fn on_pointer_left_click(
        &mut self,
        output_name: &str,
        configured_size: Option<(u32, u32)>,
        x: f64,
        y: f64,
    );
    fn on_output_scale_changed(&mut self, output_name: &str, scale: f64);
    fn initial_output_scale(&self, _output_name: &str) -> Option<f64> {
        None
    }
    fn hovered_item_index(&self, output_name: &str) -> Option<usize>;
    fn needs_text_for_dock_surface(&self) -> bool {
        false
    }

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
    fn close_all_context_menus(&mut self) -> Vec<(String, PointerAction)> {
        self.close_context_menu().into_iter().collect()
    }
    fn sync_context_menu(&mut self) -> MenuSyncOutcome;
    fn on_menu_pointer_motion(&mut self, x: f64, y: f64) -> bool;
    fn on_menu_pointer_leave(&mut self) -> bool;
    fn on_menu_scroll(&mut self, delta_y: f64) -> bool;
    fn on_menu_left_click(&mut self, x: f64, y: f64) -> MenuClickOutcome;
    fn render_menu_popup(&mut self, scale: f64, buf: &mut [u8], width_px: u32, height_px: u32);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OutputTimerKind {
    Hide,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PopupContentKind {
    Tooltip,
    ContextMenu,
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
        let shm =
            Shm::bind(&globals, &qh).map_err(|err| format!("wl_shm is unavailable: {err}"))?;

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
