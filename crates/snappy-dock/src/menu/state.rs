//! Stateful 3-page context menu controller and input/sync transitions.

use snappy_core::config::DockConfig;
use snappy_core::state::DockItem;
use snappy_core::wm_types::{WindowAction, WmCapabilities};

use super::layout::{MENU_WIDTH, MenuLayout, compute_menu_layout, find_instance, hit_test_layout};

/// Active navigation page of the 3-page context menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuPage {
    Main,
    Instance { window_id: String },
    Workspaces { window_id: String },
}

/// Result of clicking on the context menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuCommand {
    None,
    Navigate,
    DispatchAndClose(WindowAction),
    PinAndClose { class_name: String, icon: String },
    UnpinAndClose { class_name: String },
    Close,
}

/// Internal action triggered by clicking a specific row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuRowAction {
    OpenInstance { window_id: String },
    BackToMain,
    OpenWorkspaces { window_id: String },
    BackToInstance { window_id: String },
    Dispatch(WindowAction),
    Pin { class_name: String, icon: String },
    Unpin { class_name: String },
}

/// Stateful controller for an open 3-page context menu popup.
#[derive(Debug, Clone)]
pub struct ContextMenuState {
    pub output_name: String,
    pub class_name: String,
    pub app_icon: String,
    pub item_index: usize,
    pub page: MenuPage,
    pub hovered_row: Option<usize>,
    pub ws_scroll_y: f32,
    pub width: u32,
    pub height: u32,
}

impl ContextMenuState {
    /// Creates a new context menu opened on [`MenuPage::Main`] for `app`.
    pub fn new(
        output_name: String,
        item_index: usize,
        app: &DockItem,
        cfg: &DockConfig,
        caps: WmCapabilities,
    ) -> Self {
        let mut menu = Self {
            output_name,
            class_name: app.class_name.clone(),
            app_icon: app.icon.clone(),
            item_index,
            page: MenuPage::Main,
            hovered_row: None,
            ws_scroll_y: 0.0,
            width: MENU_WIDTH as u32,
            height: 1,
        };
        let _ = menu.compute_layout(cfg, app, caps);
        menu
    }

    pub(super) fn normalize_page_for_app(&mut self, app: &DockItem, caps: WmCapabilities) {
        match &self.page {
            MenuPage::Main => {}
            MenuPage::Instance { window_id } => {
                if find_instance(app, window_id).is_none() {
                    self.reset_to_main();
                }
            }
            MenuPage::Workspaces { window_id } => {
                let wid = window_id.clone();
                if find_instance(app, &wid).is_none() {
                    self.reset_to_main();
                } else if !(caps.move_to_workspace && caps.workspaces) {
                    self.page = MenuPage::Instance { window_id: wid };
                    self.hovered_row = None;
                    self.ws_scroll_y = 0.0;
                }
            }
        }
    }

    /// Synchronizes menu state against an updated [`DockItem`] snapshot.
    ///
    /// Returns `false` if the app disappeared completely and the menu should close.
    /// If the active window on Page 1/2 disappeared while other instances or the pinned
    /// entry remain, falls back to [`MenuPage::Main`].
    pub fn sync_with_app(
        &mut self,
        cfg: &DockConfig,
        app: Option<&DockItem>,
        caps: WmCapabilities,
    ) -> bool {
        let Some(app) = app else {
            return false;
        };

        self.class_name = app.class_name.clone();
        self.app_icon = app.icon.clone();
        self.normalize_page_for_app(app, caps);

        let _ = self.compute_layout(cfg, app, caps);
        true
    }

    /// Computes the logical [`MenuLayout`] for the active page, clamping `ws_scroll_y`
    /// and updating `self.width` and `self.height`.
    pub fn compute_layout(
        &mut self,
        cfg: &DockConfig,
        app: &DockItem,
        caps: WmCapabilities,
    ) -> MenuLayout {
        compute_menu_layout(self, cfg, app, caps)
    }

    /// Updates `hovered_row` from logical pointer coordinates `(x, y)`.
    /// Returns `true` if `hovered_row` changed and a redraw is needed.
    pub fn on_pointer_motion(&mut self, layout: &MenuLayout, x: f64, y: f64) -> bool {
        let next = hit_test_layout(layout, x, y);
        if next != self.hovered_row {
            self.hovered_row = next;
            true
        } else {
            false
        }
    }

    /// Clears `hovered_row` when the pointer leaves the popup surface.
    /// Returns `true` if a row was previously hovered.
    pub fn on_pointer_leave(&mut self) -> bool {
        self.hovered_row.take().is_some()
    }

    /// Scrolls the Page 2 workspace list by logical `delta_y` (positive = down).
    /// Returns `true` if `ws_scroll_y` changed.
    pub fn on_scroll(
        &mut self,
        cfg: &DockConfig,
        app: &DockItem,
        caps: WmCapabilities,
        delta_y: f64,
    ) -> bool {
        if !matches!(self.page, MenuPage::Workspaces { .. })
            || !delta_y.is_finite()
            || delta_y == 0.0
        {
            return false;
        }

        let layout = self.compute_layout(cfg, app, caps);
        if layout.ws_max_scroll <= 0.0 {
            return false;
        }

        let next = (self.ws_scroll_y + delta_y as f32).clamp(0.0, layout.ws_max_scroll);
        if (next - self.ws_scroll_y).abs() > 0.01 {
            self.ws_scroll_y = next;
            true
        } else {
            false
        }
    }

    /// Handles a left-click at logical popup coordinates `(x, y)` and returns the
    /// resulting [`MenuCommand`].
    pub fn on_click(
        &mut self,
        cfg: &DockConfig,
        app: &DockItem,
        caps: WmCapabilities,
        x: f64,
        y: f64,
    ) -> MenuCommand {
        let layout = self.compute_layout(cfg, app, caps);
        let Some(row_idx) = hit_test_layout(&layout, x, y) else {
            return MenuCommand::None;
        };
        let Some(row) = layout.rows.get(row_idx) else {
            return MenuCommand::None;
        };

        match &row.action {
            MenuRowAction::OpenInstance { window_id } => {
                self.page = MenuPage::Instance {
                    window_id: window_id.clone(),
                };
                self.hovered_row = None;
                self.ws_scroll_y = 0.0;
                let _ = self.compute_layout(cfg, app, caps);
                MenuCommand::Navigate
            }
            MenuRowAction::BackToMain => {
                self.reset_to_main();
                let _ = self.compute_layout(cfg, app, caps);
                MenuCommand::Navigate
            }
            MenuRowAction::OpenWorkspaces { window_id } => {
                self.page = MenuPage::Workspaces {
                    window_id: window_id.clone(),
                };
                self.hovered_row = None;
                self.ws_scroll_y = 0.0;
                let _ = self.compute_layout(cfg, app, caps);
                MenuCommand::Navigate
            }
            MenuRowAction::BackToInstance { window_id } => {
                self.page = MenuPage::Instance {
                    window_id: window_id.clone(),
                };
                self.hovered_row = None;
                self.ws_scroll_y = 0.0;
                let _ = self.compute_layout(cfg, app, caps);
                MenuCommand::Navigate
            }
            MenuRowAction::Dispatch(action) => MenuCommand::DispatchAndClose(action.clone()),
            MenuRowAction::Pin { class_name, icon } => MenuCommand::PinAndClose {
                class_name: class_name.clone(),
                icon: icon.clone(),
            },
            MenuRowAction::Unpin { class_name } => MenuCommand::UnpinAndClose {
                class_name: class_name.clone(),
            },
        }
    }

    fn reset_to_main(&mut self) {
        self.page = MenuPage::Main;
        self.hovered_row = None;
        self.ws_scroll_y = 0.0;
    }
}

#[cfg(test)]
pub(super) mod test_helpers {
    use super::*;
    use snappy_core::state::WindowInfo;

    pub fn make_window(
        id: &str,
        title: &str,
        active: bool,
        floating: bool,
        fullscreen: bool,
    ) -> WindowInfo {
        WindowInfo {
            id: id.to_string(),
            class_name: "kitty".to_string(),
            title: title.to_string(),
            icon: "kitty".to_string(),
            active,
            floating,
            fullscreen,
            workspace_id: 1,
            mapped: true,
            ..WindowInfo::default()
        }
    }

    pub fn make_app(is_pinned: bool, instances: Vec<WindowInfo>) -> DockItem {
        let is_active = instances.iter().any(|w| w.active);
        let primary_window_id = instances.first().map(|w| w.id.clone());
        let title = instances
            .first()
            .map(|w| w.title.clone())
            .unwrap_or_else(|| "kitty".to_string());
        DockItem {
            class_name: "kitty".to_string(),
            icon: "kitty".to_string(),
            title,
            primary_window_id,
            is_pinned,
            is_active,
            instances,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::layout::MenuRowLayout;
    use super::test_helpers::{make_app, make_window};
    use super::*;

    fn row_center(row: &MenuRowLayout) -> (f64, f64) {
        (
            (row.rect.x + row.rect.w * 0.5) as f64,
            (row.rect.y + row.rect.h * 0.5) as f64,
        )
    }

    #[test]
    fn three_page_navigation_round_trip_and_live_labels() {
        let cfg = DockConfig {
            workspace_count: 8,
            ..DockConfig::default()
        };
        let caps = WmCapabilities::full();
        let mut app = make_app(
            true,
            vec![
                make_window("0x10", "Window One", true, false, false),
                make_window("0x20", "Window Two", false, true, true),
            ],
        );

        let mut menu = ContextMenuState::new("DP-1".to_string(), 1, &app, &cfg, caps);
        assert_eq!(menu.page, MenuPage::Main);
        let layout0 = menu.compute_layout(&cfg, &app, caps);
        let labels0: Vec<&str> = layout0.rows.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(
            labels0,
            vec![
                "Window One",
                "Window Two",
                "Launch New",
                "Unpin",
                "Close All"
            ]
        );
        assert!(layout0.rows[0].is_active);
        assert_eq!(layout0.rows[0].right_text.as_deref(), Some("›"));

        let (x, y) = row_center(&layout0.rows[1]);
        assert_eq!(menu.on_click(&cfg, &app, caps, x, y), MenuCommand::Navigate);
        assert_eq!(
            menu.page,
            MenuPage::Instance {
                window_id: "0x20".to_string()
            }
        );

        let layout1 = menu.compute_layout(&cfg, &app, caps);
        let labels1: Vec<&str> = layout1.rows.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(
            labels1,
            vec![
                "Window Two",
                "Focus",
                "Toggle Tiling",
                "Restore",
                "Send to Workspace",
            ]
        );
        assert_eq!(layout1.rows[0].right_text.as_deref(), Some("‹"));

        app.instances[1].floating = false;
        app.instances[1].fullscreen = false;
        assert!(menu.sync_with_app(&cfg, Some(&app), caps));
        let layout1_updated = menu.compute_layout(&cfg, &app, caps);
        let labels1_updated: Vec<&str> = layout1_updated
            .rows
            .iter()
            .map(|r| r.text.as_str())
            .collect();
        assert_eq!(
            labels1_updated,
            vec![
                "Window Two",
                "Focus",
                "Toggle Floating",
                "Maximize",
                "Send to Workspace",
            ]
        );

        let (wx, wy) = row_center(&layout1_updated.rows[4]);
        assert_eq!(
            menu.on_click(&cfg, &app, caps, wx, wy),
            MenuCommand::Navigate
        );
        assert_eq!(
            menu.page,
            MenuPage::Workspaces {
                window_id: "0x20".to_string()
            }
        );

        let layout2 = menu.compute_layout(&cfg, &app, caps);
        assert!(layout2.rows[0].is_back);
        let (b2x, b2y) = row_center(&layout2.rows[0]);
        assert_eq!(
            menu.on_click(&cfg, &app, caps, b2x, b2y),
            MenuCommand::Navigate
        );
        assert_eq!(
            menu.page,
            MenuPage::Instance {
                window_id: "0x20".to_string()
            }
        );

        let layout1_back = menu.compute_layout(&cfg, &app, caps);
        let (b1x, b1y) = row_center(&layout1_back.rows[0]);
        assert_eq!(
            menu.on_click(&cfg, &app, caps, b1x, b1y),
            MenuCommand::Navigate
        );
        assert_eq!(menu.page, MenuPage::Main);
    }

    #[test]
    fn capability_filtering_minimal_and_no_close() {
        let cfg = DockConfig::default();
        let app = make_app(
            false,
            vec![make_window("0x1", "Only Window", true, false, false)],
        );

        let mut no_close_caps = WmCapabilities::full();
        no_close_caps.close_window = false;
        let mut menu = ContextMenuState::new("DP-1".to_string(), 0, &app, &cfg, no_close_caps);
        let layout0 = menu.compute_layout(&cfg, &app, no_close_caps);
        let labels0: Vec<&str> = layout0.rows.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(labels0, vec!["Only Window", "Launch New", "Pin"]);

        let (px, py) = row_center(&layout0.rows[2]);
        assert_eq!(
            menu.on_click(&cfg, &app, no_close_caps, px, py),
            MenuCommand::PinAndClose {
                class_name: "kitty".to_string(),
                icon: "kitty".to_string()
            }
        );

        let minimal = WmCapabilities::minimal();
        let (ix, iy) = row_center(&layout0.rows[0]);
        assert_eq!(
            menu.on_click(&cfg, &app, minimal, ix, iy),
            MenuCommand::Navigate
        );
        let layout1 = menu.compute_layout(&cfg, &app, minimal);
        let labels1: Vec<&str> = layout1.rows.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(labels1, vec!["Only Window", "Focus"]);
    }

    #[test]
    fn page_2_scrolling_clamps_and_hit_tests_correctly() {
        let cfg = DockConfig {
            workspace_count: 10,
            ..DockConfig::default()
        };
        let caps = WmCapabilities::full();
        let app = make_app(
            true,
            vec![make_window("0xabc", "Shell", true, false, false)],
        );

        let mut menu = ContextMenuState::new("DP-1".to_string(), 0, &app, &cfg, caps);
        menu.page = MenuPage::Workspaces {
            window_id: "0xabc".to_string(),
        };
        let layout_top = menu.compute_layout(&cfg, &app, caps);
        assert!(layout_top.scrollbar.is_some());
        assert_eq!(layout_top.ws_max_scroll, 160.0);

        let vp = layout_top.ws_viewport.unwrap();
        let cmd_top = menu.on_click(&cfg, &app, caps, (vp.x + 20.0) as f64, (vp.y + 10.0) as f64);
        assert_eq!(
            cmd_top,
            MenuCommand::DispatchAndClose(WindowAction::MoveToWorkspace {
                id: "0xabc".to_string(),
                workspace_id: 1,
            })
        );

        assert_eq!(
            menu.on_click(
                &cfg,
                &app,
                caps,
                (vp.x + 20.0) as f64,
                (vp.y + vp.h + 15.0) as f64
            ),
            MenuCommand::None
        );

        assert!(menu.on_scroll(&cfg, &app, caps, 500.0));
        assert!((menu.ws_scroll_y - 160.0).abs() < 0.01);
        assert!(!menu.on_scroll(&cfg, &app, caps, 20.0));

        let cmd_bottom = menu.on_click(
            &cfg,
            &app,
            caps,
            (vp.x + 20.0) as f64,
            (vp.y + vp.h - 10.0) as f64,
        );
        assert_eq!(
            cmd_bottom,
            MenuCommand::DispatchAndClose(WindowAction::MoveToWorkspace {
                id: "0xabc".to_string(),
                workspace_id: 10,
            })
        );
    }

    #[test]
    fn sync_with_app_handles_window_disappearance_and_app_removal() {
        let cfg = DockConfig::default();
        let caps = WmCapabilities::full();
        let mut app = make_app(
            true,
            vec![
                make_window("0x1", "Win 1", true, false, false),
                make_window("0x2", "Win 2", false, false, false),
            ],
        );

        let mut menu = ContextMenuState::new("DP-1".to_string(), 0, &app, &cfg, caps);
        menu.page = MenuPage::Workspaces {
            window_id: "0x2".to_string(),
        };

        app.instances.retain(|w| w.id != "0x2");
        assert!(menu.sync_with_app(&cfg, Some(&app), caps));
        assert_eq!(menu.page, MenuPage::Main);

        assert!(!menu.sync_with_app(&cfg, None, caps));
    }

    #[test]
    fn pointer_motion_and_leave_update_hovered_row_cleanly() {
        let cfg = DockConfig::default();
        let caps = WmCapabilities::full();
        let app = make_app(true, vec![make_window("0x1", "Win 1", true, false, false)]);

        let mut menu = ContextMenuState::new("DP-1".to_string(), 0, &app, &cfg, caps);
        let layout = menu.compute_layout(&cfg, &app, caps);
        assert!(menu.hovered_row.is_none());

        let (x0, y0) = row_center(&layout.rows[0]);
        assert!(menu.on_pointer_motion(&layout, x0, y0));
        assert_eq!(menu.hovered_row, Some(0));
        assert!(!menu.on_pointer_motion(&layout, x0 + 1.0, y0));

        let (x1, y1) = row_center(&layout.rows[1]);
        assert!(menu.on_pointer_motion(&layout, x1, y1));
        assert_eq!(menu.hovered_row, Some(1));

        assert!(menu.on_pointer_leave());
        assert!(menu.hovered_row.is_none());
        assert!(!menu.on_pointer_leave());
    }
}
