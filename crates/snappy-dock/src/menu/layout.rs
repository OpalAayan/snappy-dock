//! Tooltip measurement and 3-page context menu geometry & hit-testing.

use snappy_core::color::Color;
use snappy_core::config::{DockConfig, FontWeight};
use snappy_core::state::{DockItem, WindowInfo, window_ids_match};
use snappy_core::wm_types::{WindowAction, WmCapabilities};

use super::state::{ContextMenuState, MenuPage, MenuRowAction};
use crate::layout::{DisplayItem, FRect};
use crate::text::TextEngine;

/// Gap between the anchored dock icon and tooltip / context menu popup (logical px).
pub const POPUP_EDGE_GAP: i32 = 8;

/// Horizontal padding inside tooltip pill (logical px).
pub const TOOLTIP_PAD_X: i32 = 8;
/// Vertical padding inside tooltip pill (logical px).
pub const TOOLTIP_PAD_Y: i32 = 5;
/// Corner radius of tooltip pill (logical px).
pub const TOOLTIP_RADIUS: f32 = 8.0;
/// Font size for tooltip text (logical px).
pub const TOOLTIP_FONT_SIZE: f32 = 12.0;
/// Maximum logical width of tooltip popup.
pub const TOOLTIP_MAX_WIDTH: i32 = 320;

/// Fixed logical width of the context menu popup.
pub const MENU_WIDTH: i32 = 260;
/// Outer corner radius of the context menu (logical px).
pub const MENU_RADIUS: f32 = 12.0;
/// Outer padding inside the context menu card (logical px).
pub const MENU_PADDING: i32 = 6;
/// Vertical spacing between menu rows/separators (logical px).
pub const MENU_SPACING: i32 = 2;
/// Height of a clickable menu row (logical px).
pub const MENU_ITEM_HEIGHT: i32 = 30;
/// Height of a horizontal menu separator slot (logical px).
pub const MENU_SEP_HEIGHT: i32 = 9;
/// Height of the app icon + class name header (logical px).
pub const MENU_HEADER_HEIGHT: i32 = 38;
/// Gap below the header separator before page rows (logical px).
pub const MENU_HEADER_MARGIN: i32 = 4;
/// Maximum number of workspace rows visible simultaneously before scrolling on Page 2.
pub const MAX_VISIBLE_WORKSPACES: usize = 5;
/// Soft-red label color for Close / Close All actions.
pub const MENU_CLOSE_TEXT_COLOR: Color = Color::from_rgba(255, 153, 153, 230);

/// Geometry and styling metadata for a single interactive menu row.
#[derive(Debug, Clone, PartialEq)]
pub struct MenuRowLayout {
    pub rect: FRect,
    pub text: String,
    pub right_text: Option<String>,
    pub is_bold: bool,
    pub is_active: bool,
    pub is_back: bool,
    pub show_app_icon: bool,
    pub text_color: Color,
    pub in_scroll_viewport: bool,
    pub action: MenuRowAction,
}

/// Geometry of the Page 2 workspace scrollbar.
#[derive(Debug, Clone, PartialEq)]
pub struct ScrollbarLayout {
    pub track_rect: FRect,
    pub thumb_rect: FRect,
}

/// Computed logical layout for the active context menu page.
#[derive(Debug, Clone, PartialEq)]
pub struct MenuLayout {
    pub width: u32,
    pub height: u32,
    pub header_rect: FRect,
    pub header_sep_rect: FRect,
    pub rows: Vec<MenuRowLayout>,
    pub separators: Vec<FRect>,
    pub ws_viewport: Option<FRect>,
    pub ws_content_height: f32,
    pub ws_max_scroll: f32,
    pub scrollbar: Option<ScrollbarLayout>,
}

/// Returns the display label shown in a hover tooltip for `item`.
pub fn tooltip_text_for_item(item: &DisplayItem) -> String {
    match item {
        DisplayItem::Launcher => "Applications".to_string(),
        DisplayItem::App(app) => {
            if app.title.is_empty() {
                app.class_name.clone()
            } else {
                app.title.clone()
            }
        }
    }
}

/// Measures the logical `(width, height)` required for a tooltip displaying `text`,
/// clamped to [`TOOLTIP_MAX_WIDTH`].
pub fn measure_tooltip(cfg: &DockConfig, text: &str, text_engine: &mut TextEngine) -> (u32, u32) {
    let max_text_w = (TOOLTIP_MAX_WIDTH - TOOLTIP_PAD_X * 2).max(1) as f32;
    let ellipsized = text_engine.ellipsize_line(
        text,
        &cfg.font_family,
        FontWeight::Normal,
        TOOLTIP_FONT_SIZE,
        max_text_w,
    );
    let (tw, th) = text_engine.measure_line(
        &ellipsized,
        &cfg.font_family,
        FontWeight::Normal,
        TOOLTIP_FONT_SIZE,
    );
    let width = (tw.ceil() as i32 + TOOLTIP_PAD_X * 2).clamp(1, TOOLTIP_MAX_WIDTH) as u32;
    let height = (th.ceil() as i32 + TOOLTIP_PAD_Y * 2).max(1) as u32;
    (width, height)
}

pub(super) fn compute_menu_layout(
    menu: &mut ContextMenuState,
    cfg: &DockConfig,
    app: &DockItem,
    caps: WmCapabilities,
) -> MenuLayout {
    let content_w = (MENU_WIDTH - MENU_PADDING * 2) as f32;
    let pad = MENU_PADDING as f32;
    let header_rect = FRect::new(pad, pad, content_w, MENU_HEADER_HEIGHT as f32);
    let header_sep_rect = FRect::new(
        pad + 6.0,
        pad + MENU_HEADER_HEIGHT as f32 - 1.0,
        (content_w - 12.0).max(0.0),
        1.0,
    );

    menu.normalize_page_for_app(app, caps);

    let start_y = pad + MENU_HEADER_HEIGHT as f32 + MENU_HEADER_MARGIN as f32;
    let mut rows = Vec::new();
    let mut separators = Vec::new();
    let mut ws_viewport = None;
    let mut ws_content_height = 0.0_f32;
    let mut ws_max_scroll = 0.0_f32;
    let mut scrollbar = None;

    let page_bottom_y = match &menu.page {
        MenuPage::Main => build_main_page(
            cfg,
            app,
            caps,
            pad,
            start_y,
            content_w,
            &mut rows,
            &mut separators,
        ),
        MenuPage::Instance { window_id } => {
            if let Some(win) = find_instance(app, window_id) {
                build_instance_page(
                    cfg,
                    app,
                    win,
                    caps,
                    pad,
                    start_y,
                    content_w,
                    &mut rows,
                    &mut separators,
                )
            } else {
                build_main_page(
                    cfg,
                    app,
                    caps,
                    pad,
                    start_y,
                    content_w,
                    &mut rows,
                    &mut separators,
                )
            }
        }
        MenuPage::Workspaces { window_id } => {
            let res = build_workspaces_page(
                cfg,
                window_id,
                pad,
                start_y,
                content_w,
                &mut menu.ws_scroll_y,
                &mut rows,
                &mut separators,
            );
            ws_viewport = Some(res.viewport);
            ws_content_height = res.content_height;
            ws_max_scroll = res.max_scroll;
            scrollbar = res.scrollbar;
            res.viewport.y + res.viewport.h
        }
    };

    let total_height = ((page_bottom_y + pad).ceil() as i32).max(1) as u32;
    let total_width = MENU_WIDTH.max(1) as u32;

    menu.width = total_width;
    menu.height = total_height;
    if let Some(idx) = menu.hovered_row
        && idx >= rows.len()
    {
        menu.hovered_row = None;
    }

    MenuLayout {
        width: total_width,
        height: total_height,
        header_rect,
        header_sep_rect,
        rows,
        separators,
        ws_viewport,
        ws_content_height,
        ws_max_scroll,
        scrollbar,
    }
}

pub(super) fn find_instance<'a>(app: &'a DockItem, window_id: &str) -> Option<&'a WindowInfo> {
    app.instances
        .iter()
        .find(|w| window_ids_match(&w.id, window_id))
}

pub(super) fn hit_test_layout(layout: &MenuLayout, x: f64, y: f64) -> Option<usize> {
    if !x.is_finite() || !y.is_finite() {
        return None;
    }
    let px = x as f32;
    let py = y as f32;

    for (idx, row) in layout.rows.iter().enumerate() {
        if row.in_scroll_viewport {
            let Some(vp) = layout.ws_viewport else {
                continue;
            };
            if !point_in_frect(px, py, vp) {
                continue;
            }
        }
        if point_in_frect(px, py, row.rect) {
            return Some(idx);
        }
    }
    None
}

fn point_in_frect(x: f32, y: f32, rect: FRect) -> bool {
    rect.w > 0.0
        && rect.h > 0.0
        && x >= rect.x
        && x < rect.x + rect.w
        && y >= rect.y
        && y < rect.y + rect.h
}

#[allow(clippy::too_many_arguments)]
fn build_main_page(
    cfg: &DockConfig,
    app: &DockItem,
    caps: WmCapabilities,
    x: f32,
    mut y: f32,
    w: f32,
    rows: &mut Vec<MenuRowLayout>,
    separators: &mut Vec<FRect>,
) -> f32 {
    let row_h = MENU_ITEM_HEIGHT as f32;
    let spacing = MENU_SPACING as f32;

    for win in &app.instances {
        let label = if win.title.is_empty() {
            app.class_name.clone()
        } else {
            win.title.clone()
        };
        rows.push(MenuRowLayout {
            rect: FRect::new(x, y, w, row_h),
            text: label,
            right_text: Some("›".to_string()),
            is_bold: win.active,
            is_active: win.active,
            is_back: false,
            show_app_icon: true,
            text_color: cfg.theme.menu_text_color,
            in_scroll_viewport: false,
            action: MenuRowAction::OpenInstance {
                window_id: win.id.clone(),
            },
        });
        y += row_h + spacing;
    }

    if !app.instances.is_empty() {
        separators.push(separator_line_rect(x, y, w));
        y += MENU_SEP_HEIGHT as f32 + spacing;
    }

    rows.push(MenuRowLayout {
        rect: FRect::new(x, y, w, row_h),
        text: "Launch New".to_string(),
        right_text: None,
        is_bold: false,
        is_active: false,
        is_back: false,
        show_app_icon: false,
        text_color: cfg.theme.menu_text_color,
        in_scroll_viewport: false,
        action: MenuRowAction::Dispatch(WindowAction::LaunchClass {
            class_name: app.class_name.clone(),
        }),
    });
    y += row_h + spacing;

    let pin_action = if app.is_pinned {
        MenuRowAction::Unpin {
            class_name: app.class_name.clone(),
        }
    } else {
        MenuRowAction::Pin {
            class_name: app.class_name.clone(),
            icon: app.icon.clone(),
        }
    };
    rows.push(MenuRowLayout {
        rect: FRect::new(x, y, w, row_h),
        text: if app.is_pinned { "Unpin" } else { "Pin" }.to_string(),
        right_text: None,
        is_bold: false,
        is_active: false,
        is_back: false,
        show_app_icon: false,
        text_color: cfg.theme.menu_text_color,
        in_scroll_viewport: false,
        action: pin_action,
    });
    y += row_h;

    if !app.instances.is_empty() && caps.close_window {
        y += spacing;
        let (close_label, close_action) = if app.instances.len() > 1 {
            (
                "Close All".to_string(),
                WindowAction::CloseAll {
                    class_name: app.class_name.clone(),
                },
            )
        } else {
            let wid = app
                .instances
                .first()
                .map(|w| w.id.clone())
                .unwrap_or_default();
            ("Close".to_string(), WindowAction::Close { id: wid })
        };
        rows.push(MenuRowLayout {
            rect: FRect::new(x, y, w, row_h),
            text: close_label,
            right_text: None,
            is_bold: false,
            is_active: false,
            is_back: false,
            show_app_icon: false,
            text_color: MENU_CLOSE_TEXT_COLOR,
            in_scroll_viewport: false,
            action: MenuRowAction::Dispatch(close_action),
        });
        y += row_h;
    }

    y
}

#[allow(clippy::too_many_arguments)]
fn build_instance_page(
    cfg: &DockConfig,
    app: &DockItem,
    win: &WindowInfo,
    caps: WmCapabilities,
    x: f32,
    mut y: f32,
    w: f32,
    rows: &mut Vec<MenuRowLayout>,
    separators: &mut Vec<FRect>,
) -> f32 {
    let row_h = MENU_ITEM_HEIGHT as f32;
    let spacing = MENU_SPACING as f32;

    let title = if win.title.is_empty() {
        app.class_name.clone()
    } else {
        win.title.clone()
    };
    rows.push(MenuRowLayout {
        rect: FRect::new(x, y, w, row_h),
        text: title,
        right_text: Some("‹".to_string()),
        is_bold: true,
        is_active: false,
        is_back: false,
        show_app_icon: true,
        text_color: cfg.theme.menu_text_color,
        in_scroll_viewport: false,
        action: MenuRowAction::BackToMain,
    });
    y += row_h;

    let mut actions: Vec<(String, Option<String>, MenuRowAction)> = Vec::new();
    if caps.focus_window {
        actions.push((
            "Focus".to_string(),
            None,
            MenuRowAction::Dispatch(WindowAction::Focus { id: win.id.clone() }),
        ));
    }
    if caps.toggle_floating {
        actions.push((
            if win.floating {
                "Toggle Tiling"
            } else {
                "Toggle Floating"
            }
            .to_string(),
            None,
            MenuRowAction::Dispatch(WindowAction::ToggleFloat { id: win.id.clone() }),
        ));
    }
    if caps.toggle_fullscreen {
        actions.push((
            if win.fullscreen {
                "Restore"
            } else {
                "Maximize"
            }
            .to_string(),
            None,
            MenuRowAction::Dispatch(WindowAction::ToggleFullscreen { id: win.id.clone() }),
        ));
    }
    if caps.move_to_workspace && caps.workspaces {
        actions.push((
            "Send to Workspace".to_string(),
            Some("›".to_string()),
            MenuRowAction::OpenWorkspaces {
                window_id: win.id.clone(),
            },
        ));
    }

    if !actions.is_empty() {
        y += spacing;
        separators.push(separator_line_rect(x, y, w));
        y += MENU_SEP_HEIGHT as f32;

        for (label, right_text, action) in actions {
            y += spacing;
            rows.push(MenuRowLayout {
                rect: FRect::new(x, y, w, row_h),
                text: label,
                right_text,
                is_bold: false,
                is_active: false,
                is_back: false,
                show_app_icon: false,
                text_color: cfg.theme.menu_text_color,
                in_scroll_viewport: false,
                action,
            });
            y += row_h;
        }
    }

    y
}

struct WorkspacesBuildResult {
    viewport: FRect,
    content_height: f32,
    max_scroll: f32,
    scrollbar: Option<ScrollbarLayout>,
}

#[allow(clippy::too_many_arguments)]
fn build_workspaces_page(
    cfg: &DockConfig,
    window_id: &str,
    x: f32,
    mut y: f32,
    w: f32,
    ws_scroll_y: &mut f32,
    rows: &mut Vec<MenuRowLayout>,
    separators: &mut Vec<FRect>,
) -> WorkspacesBuildResult {
    let row_h = MENU_ITEM_HEIGHT as f32;
    let spacing = MENU_SPACING as f32;

    rows.push(MenuRowLayout {
        rect: FRect::new(x, y, w, row_h),
        text: "Send to Workspace".to_string(),
        right_text: None,
        is_bold: true,
        is_active: false,
        is_back: true,
        show_app_icon: false,
        text_color: cfg.theme.menu_text_color,
        in_scroll_viewport: false,
        action: MenuRowAction::BackToInstance {
            window_id: window_id.to_string(),
        },
    });
    y += row_h + spacing;

    separators.push(separator_line_rect(x, y, w));
    y += MENU_SEP_HEIGHT as f32 + spacing;

    let ws_count = cfg.workspace_count.max(1) as usize;
    let visible_count = ws_count.min(MAX_VISIBLE_WORKSPACES);
    let viewport_h =
        (visible_count as f32) * row_h + (visible_count.saturating_sub(1) as f32) * spacing;
    let content_h = (ws_count as f32) * row_h + (ws_count.saturating_sub(1) as f32) * spacing;
    let max_scroll = (content_h - viewport_h).max(0.0);

    if !ws_scroll_y.is_finite() {
        *ws_scroll_y = 0.0;
    }
    *ws_scroll_y = ws_scroll_y.clamp(0.0, max_scroll);

    let viewport = FRect::new(x, y, w, viewport_h);

    for idx in 0..ws_count {
        let ws_id = (idx + 1) as i32;
        let row_y = y + (idx as f32) * (row_h + spacing) - *ws_scroll_y;
        rows.push(MenuRowLayout {
            rect: FRect::new(x, row_y, w, row_h),
            text: format!("Workspace {ws_id}"),
            right_text: None,
            is_bold: false,
            is_active: false,
            is_back: false,
            show_app_icon: false,
            text_color: cfg.theme.menu_text_color,
            in_scroll_viewport: true,
            action: MenuRowAction::Dispatch(WindowAction::MoveToWorkspace {
                id: window_id.to_string(),
                workspace_id: ws_id,
            }),
        });
    }

    let scrollbar = if max_scroll > 0.0 {
        let track_x = x + w - 4.0;
        let track_y = y + 2.0;
        let track_h = (viewport_h - 4.0).max(1.0);
        let ratio = (viewport_h / content_h.max(1.0)).clamp(0.0, 1.0);
        let thumb_h = (track_h * ratio).max(16.0).min(track_h);
        let thumb_travel = (track_h - thumb_h).max(0.0);
        let scroll_frac = (*ws_scroll_y / max_scroll).clamp(0.0, 1.0);
        let thumb_y = track_y + thumb_travel * scroll_frac;
        Some(ScrollbarLayout {
            track_rect: FRect::new(track_x, track_y, 3.0, track_h),
            thumb_rect: FRect::new(track_x, thumb_y, 3.0, thumb_h),
        })
    } else {
        None
    };

    WorkspacesBuildResult {
        viewport,
        content_height: content_h,
        max_scroll,
        scrollbar,
    }
}

fn separator_line_rect(x: f32, slot_y: f32, w: f32) -> FRect {
    let line_w = (w - 24.0).max(0.0);
    let line_x = x + (w - line_w) * 0.5;
    let line_y = slot_y + ((MENU_SEP_HEIGHT as f32 - 1.0) * 0.5);
    FRect::new(line_x, line_y, line_w, 1.0)
}
