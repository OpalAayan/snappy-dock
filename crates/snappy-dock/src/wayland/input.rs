//! Wayland seat/pointer/keyboard handlers and per-output calloop delay timers.

use std::collections::HashMap;
use std::time::Duration;

use calloop::RegistrationToken;
use calloop::timer::{TimeoutAction, Timer};
use smithay_client_toolkit::seat::{
    Capability, SeatHandler, SeatState,
    keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers},
    pointer::{PointerEvent, PointerEventKind, PointerHandler},
};
use wayland_client::{
    Connection, QueueHandle,
    protocol::{wl_keyboard, wl_pointer, wl_seat, wl_surface},
};

use super::{
    DockView, MenuClickOutcome, OutputTimerKind, PopupContentKind, RightClickOutcome, WaylandDock,
};
use crate::snappy::PointerAction;

/// Linux evdev code for the primary (left) mouse button.
const BTN_LEFT: u32 = 0x110;
/// Linux evdev code for the secondary (right) mouse button.
const BTN_RIGHT: u32 = 0x111;

impl<V: DockView + 'static> WaylandDock<V> {
    pub(super) fn apply_pointer_action(
        &mut self,
        idx: usize,
        output_name: &str,
        action: PointerAction,
    ) {
        if action.cancel_hide {
            self.cancel_output_timer(OutputTimerKind::Hide, output_name);
        }

        if let Some(delay_ms) = action.schedule_hide_ms {
            self.schedule_output_timer(OutputTimerKind::Hide, idx, output_name, delay_ms);
        }

        if action.needs_redraw {
            self.schedule_draw(idx);
        }

        if self.view.hovered_item_index(output_name).is_none()
            && (self
                .tooltip_popup
                .as_ref()
                .is_some_and(|p| p.output_name == output_name)
                || self
                    .tooltip_pending_item
                    .as_ref()
                    .is_some_and(|(o, _)| o == output_name))
        {
            self.cancel_tooltip_timer_and_hide();
        }
    }

    fn timer_map_mut(&mut self, kind: OutputTimerKind) -> &mut HashMap<String, RegistrationToken> {
        match kind {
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

    pub(super) fn cancel_output_timers_for(&mut self, output_name: &str) {
        self.cancel_output_timer(OutputTimerKind::Hide, output_name);
    }

    pub(super) fn cancel_all_timers(&mut self) {
        if let Some(ref handle) = self.loop_handle {
            for (_, token) in self.hide_timers.drain() {
                handle.remove(token);
            }
        } else {
            self.hide_timers.clear();
        }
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

    fn handle_pointer_capability_lost(&mut self) {
        if !self.pointers.is_empty() {
            return;
        }
        self.pressed_surface = None;
        self.cancel_tooltip_timer_and_hide();
        let Some(surface) = self.pointer_surface.take() else {
            return;
        };
        if self
            .menu_popup
            .as_ref()
            .is_some_and(|p| p.popup.wl_surface() == &surface)
        {
            if self.view.on_menu_pointer_leave() {
                self.render_active_popup(PopupContentKind::ContextMenu);
            }
        } else if let Some(idx) = self.surface_index_for_wl(&surface) {
            let output_name = self.surfaces[idx].output_name.clone();
            let configured_size = self.surfaces[idx].configured_size;
            let action = self.view.on_pointer_leave(&output_name, configured_size);
            self.apply_pointer_action(idx, &output_name, action);
        }
    }

    pub(super) fn prune_stale_pointer_surfaces(&mut self) {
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
            self.handle_pointer_capability_lost();
        } else if capability == Capability::Keyboard {
            self.release_seat_keyboards(&seat);
        }
    }

    fn remove_seat(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        self.release_seat_pointers(&seat);
        self.handle_pointer_capability_lost();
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
                        if self
                            .view
                            .on_menu_pointer_motion(event.position.0, event.position.1)
                        {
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
                        RightClickOutcome::CloseMenu(actions) => {
                            self.menu_popup = None;
                            self.prune_stale_pointer_surfaces();
                            for (target_out, action) in actions {
                                self.apply_output_action(&target_out, action);
                            }
                        }
                        RightClickOutcome::OpenMenu { launch, actions } => {
                            self.menu_popup = None;
                            self.prune_stale_pointer_surfaces();
                            for (target_out, action) in actions {
                                self.apply_output_action(&target_out, action);
                            }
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
