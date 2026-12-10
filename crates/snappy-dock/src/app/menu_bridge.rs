//! Tooltip and context-menu popup bridge for [`DockApp`].

use snappy_core::config::DockMode;
use snappy_dock::layout::{DisplayItem, FRect, HitKind};
use snappy_dock::menu::{
    ContextMenuState, MenuCommand, MenuLayout, measure_tooltip, render_context_menu,
    render_tooltip, tooltip_text_for_item,
};
use snappy_dock::snappy::PointerAction;
use snappy_dock::wayland::{MenuClickOutcome, MenuSyncOutcome, PopupLaunch, RightClickOutcome};
use snappy_wm::WmBackend;

use super::{DockApp, leave_hide_delay_ms};

impl DockApp {
    pub(super) fn compute_hovered_item_index(&self, output_name: &str) -> Option<usize> {
        if self.active_menu.is_some() {
            return None;
        }
        let entry = self.outputs.get(output_name)?;
        if !entry.autohide.allows_interaction() {
            return None;
        }
        entry
            .hovered_index
            .filter(|&idx| idx < self.display_items.len())
    }

    pub(super) fn compute_hovered_tooltip_target(
        &mut self,
        output_name: &str,
    ) -> Option<(usize, PopupLaunch)> {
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
        if !self.text_engine_ready() {
            return None;
        }
        let te = self.text_engine.as_mut()?;
        let logical_size = measure_tooltip(&self.cfg, &text, te);
        Some((
            idx,
            PopupLaunch {
                anchor_rect,
                logical_size,
            },
        ))
    }

    pub(super) fn render_tooltip_for_output(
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
        if !self.text_engine_ready() {
            buf.fill(0);
            return;
        }
        let Some(te) = self.text_engine.as_mut() else {
            buf.fill(0);
            return;
        };
        render_tooltip(&self.cfg, &text, te, scale, buf, width_px, height_px);
    }

    pub(super) fn handle_pointer_right_click(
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
            let actions = self.unlock_all_menus();
            if !actions.is_empty() {
                return RightClickOutcome::CloseMenu(actions);
            }
            return RightClickOutcome::Ignore;
        };

        if let Some((ref cur, _)) = self.active_menu
            && cur.output_name == output_name
            && cur.class_name.eq_ignore_ascii_case(&app.class_name)
        {
            return RightClickOutcome::CloseMenu(self.unlock_all_menus());
        }

        // Clear any pre-existing menu on another output before opening the new one.
        let mut actions = self.unlock_all_menus();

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
        let anchor_rect = layout.items[item_index].icon_bg_rect;
        let hide_react = entry.autohide.set_menu_open(true, hide_delay);

        let mut menu = ContextMenuState::new(output_name.to_string(), item_index, &app, cfg, caps);
        let menu_layout = menu.compute_layout(cfg, &app, caps);
        let launch = PopupLaunch {
            anchor_rect,
            logical_size: (menu_layout.width, menu_layout.height),
        };
        self.active_menu = Some((menu, menu_layout));

        let open_action = PointerAction {
            needs_redraw: true,
            ..Default::default()
        }
        .merge(hide_react);
        if let Some((_, existing)) = actions.iter_mut().find(|(name, _)| name == output_name) {
            *existing = PointerAction {
                needs_redraw: existing.needs_redraw || open_action.needs_redraw,
                schedule_hide_ms: if open_action.cancel_hide {
                    None
                } else {
                    open_action.schedule_hide_ms.or(existing.schedule_hide_ms)
                },
                cancel_hide: existing.cancel_hide || open_action.cancel_hide,
            };
        } else {
            actions.push((output_name.to_string(), open_action));
        }

        RightClickOutcome::OpenMenu { launch, actions }
    }

    pub(super) fn unlock_all_menus(&mut self) -> Vec<(String, PointerAction)> {
        let active_output = self.active_menu.take().map(|(menu, _)| menu.output_name);
        let hide_delay = leave_hide_delay_ms(&self.cfg);
        let is_snappy = self.cfg.mode == DockMode::Snappy;
        let mut actions = Vec::new();

        for (name, entry) in &mut self.outputs {
            let was_active_output = active_output.as_deref() == Some(name.as_str());
            let was_menu_open = entry.autohide.is_menu_open();
            let unfroze = entry.animator.unfreeze_menu();
            let hide_react = entry.autohide.set_menu_open(false, hide_delay);

            if was_active_output || was_menu_open || unfroze {
                entry.hovered_index = None;
                let action = PointerAction {
                    needs_redraw: unfroze || (was_active_output && is_snappy),
                    ..Default::default()
                }
                .merge(hide_react);
                actions.push((name.clone(), action));
            }
        }

        actions
    }

    pub(super) fn close_menu_and_unlock(&mut self) -> Option<(String, PointerAction)> {
        let preferred_output = self
            .active_menu
            .as_ref()
            .map(|(menu, _)| menu.output_name.clone());
        let mut actions = self.unlock_all_menus();
        if let Some(ref target) = preferred_output
            && let Some(pos) = actions.iter().position(|(name, _)| name == target)
        {
            return Some(actions.swap_remove(pos));
        }
        actions.into_iter().next()
    }

    pub(super) fn sync_open_context_menu(&mut self) -> MenuSyncOutcome {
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

    pub(super) fn handle_menu_pointer_motion(&mut self, x: f64, y: f64) -> bool {
        let Some((ref mut menu, ref layout)) = self.active_menu else {
            return false;
        };
        menu.on_pointer_motion(layout, x, y)
    }

    pub(super) fn handle_menu_pointer_leave(&mut self) -> bool {
        let Some((ref mut menu, _)) = self.active_menu else {
            return false;
        };
        menu.on_pointer_leave()
    }

    pub(super) fn handle_menu_scroll(&mut self, delta_y: f64) -> bool {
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

    pub(super) fn handle_menu_left_click(&mut self, x: f64, y: f64) -> MenuClickOutcome {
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

    pub(super) fn render_open_menu_popup(
        &mut self,
        scale: f64,
        buf: &mut [u8],
        width_px: u32,
        height_px: u32,
    ) {
        if !self.text_engine_ready() {
            buf.fill(0);
            return;
        }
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
        let Some(te) = self.text_engine.as_mut() else {
            buf.fill(0);
            return;
        };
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
