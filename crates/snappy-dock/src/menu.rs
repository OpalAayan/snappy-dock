//! Hover tooltips and 3-page context menu state, layout, hit-testing, and pure-CPU rendering.

use snappy_core::color::Color;
use snappy_core::config::{DockConfig, FontWeight};
use snappy_core::state::{DockItem, WindowInfo, window_ids_match};
use snappy_core::wm_types::{WindowAction, WmCapabilities};
use snappy_icons::cache::IconCache;
use tiny_skia::{
    FillRule, FilterQuality, GradientStop, LinearGradient, Paint, Path, PathBuilder, Pixmap,
    PixmapMut, PixmapPaint, Point, Rect as SkiaRect, SpreadMode, Stroke, Transform,
};

use crate::layout::{DisplayItem, FRect};
use crate::render::swizzle_rgba_to_bgra;
use crate::text::{TextEngine, TextStyle};

const KAPPA: f32 = 0.552_284_8;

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

const MENU_ITEM_RADIUS: f32 = 6.0;
const MENU_ITEM_FONT_SIZE: f32 = 13.0;
const MENU_HEADER_FONT_SIZE: f32 = 13.0;
const MENU_CHEVRON_FONT_SIZE: f32 = 16.0;
const MENU_INNER_HIGHLIGHT: Color = Color::from_rgba(255, 255, 255, 8);
const SCROLLBAR_TRACK_COLOR: Color = Color::from_rgba(255, 255, 255, 10);
const SCROLLBAR_THUMB_COLOR: Color = Color::from_rgba(255, 255, 255, 38);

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
pub fn measure_tooltip(
    cfg: &DockConfig,
    text: &str,
    text_engine: &mut TextEngine,
) -> (u32, u32) {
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

/// Renders a hover tooltip pill into `buf` (`width_px * height_px * 4`) and swizzles RGBA -> BGRA.
pub fn render_tooltip(
    cfg: &DockConfig,
    text: &str,
    text_engine: &mut TextEngine,
    scale: f64,
    buf: &mut [u8],
    width_px: u32,
    height_px: u32,
) {
    buf.fill(0);
    if width_px == 0 || height_px == 0 {
        return;
    }

    let scale_f = sanitize_scale(scale);
    {
        let Some(mut pixmap) = PixmapMut::from_bytes(buf, width_px, height_px) else {
            tracing::warn!(
                width_px,
                height_px,
                buf_len = buf.len(),
                "Failed to wrap tooltip buffer as tiny-skia PixmapMut"
            );
            return;
        };

        let w_px = width_px as f32;
        let h_px = height_px as f32;
        let radius_px = (TOOLTIP_RADIUS * scale_f).min(w_px.min(h_px) * 0.5);

        if let Some(bg_path) = rounded_rect_path(0.0, 0.0, w_px, h_px, radius_px) {
            let paint = solid_paint(cfg.theme.menu_bg);
            pixmap.fill_path(&bg_path, &paint, FillRule::Winding, Transform::identity(), None);
        }

        draw_inset_border(
            &mut pixmap,
            0.0,
            0.0,
            w_px,
            h_px,
            radius_px,
            1.0 * scale_f,
            cfg.theme.menu_border,
        );

        let w_log = w_px / scale_f;
        let h_log = h_px / scale_f;
        let max_text_w = (w_log - (TOOLTIP_PAD_X * 2) as f32).max(1.0);
        let style = TextStyle {
            family: &cfg.font_family,
            weight: FontWeight::Normal,
            font_size: TOOLTIP_FONT_SIZE,
            color: cfg.theme.text_color,
        };
        text_engine.draw_text(
            &mut pixmap,
            text,
            style,
            TOOLTIP_PAD_X as f32,
            0.0,
            Some(max_text_w),
            true,
            h_log,
            scale_f,
        );
    }

    swizzle_rgba_to_bgra(buf);
}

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
        let content_w = (MENU_WIDTH - MENU_PADDING * 2) as f32;
        let pad = MENU_PADDING as f32;
        let header_rect = FRect::new(pad, pad, content_w, MENU_HEADER_HEIGHT as f32);
        let header_sep_rect = FRect::new(
            pad + 6.0,
            pad + MENU_HEADER_HEIGHT as f32 - 1.0,
            (content_w - 12.0).max(0.0),
            1.0,
        );

        // Normalize page if the target window vanished or workspace capability is absent.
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

        let start_y = pad + MENU_HEADER_HEIGHT as f32 + MENU_HEADER_MARGIN as f32;
        let mut rows = Vec::new();
        let mut separators = Vec::new();
        let mut ws_viewport = None;
        let mut ws_content_height = 0.0_f32;
        let mut ws_max_scroll = 0.0_f32;
        let mut scrollbar = None;

        let page_bottom_y = match &self.page {
            MenuPage::Main => {
                build_main_page(cfg, app, caps, pad, start_y, content_w, &mut rows, &mut separators)
            }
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
                    build_main_page(cfg, app, caps, pad, start_y, content_w, &mut rows, &mut separators)
                }
            }
            MenuPage::Workspaces { window_id } => {
                let res = build_workspaces_page(
                    cfg,
                    window_id,
                    pad,
                    start_y,
                    content_w,
                    &mut self.ws_scroll_y,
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

        self.width = total_width;
        self.height = total_height;
        if let Some(idx) = self.hovered_row
            && idx >= rows.len()
        {
            self.hovered_row = None;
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

/// Renders the context menu into `buf` (`width_px * height_px * 4`) and swizzles RGBA -> BGRA.
#[allow(clippy::too_many_arguments)]
pub fn render_context_menu(
    cfg: &DockConfig,
    menu: &ContextMenuState,
    layout: &MenuLayout,
    app: &DockItem,
    icon_cache: &mut IconCache,
    text_engine: &mut TextEngine,
    scale: f64,
    buf: &mut [u8],
    width_px: u32,
    height_px: u32,
) {
    buf.fill(0);
    if width_px == 0 || height_px == 0 {
        return;
    }

    let scale_f = sanitize_scale(scale);
    {
        let Some(mut pixmap) = PixmapMut::from_bytes(buf, width_px, height_px) else {
            tracing::warn!(
                width_px,
                height_px,
                buf_len = buf.len(),
                "Failed to wrap menu buffer as tiny-skia PixmapMut"
            );
            return;
        };

        let w_px = width_px as f32;
        let h_px = height_px as f32;
        let radius_px = (MENU_RADIUS * scale_f).min(w_px.min(h_px) * 0.5);

        // Outer menu background + border + subtle inner highlight
        if let Some(bg_path) = rounded_rect_path(0.0, 0.0, w_px, h_px, radius_px) {
            let paint = solid_paint(cfg.theme.menu_bg);
            pixmap.fill_path(&bg_path, &paint, FillRule::Winding, Transform::identity(), None);
        }
        draw_inset_border(
            &mut pixmap,
            0.0,
            0.0,
            w_px,
            h_px,
            radius_px,
            1.0 * scale_f,
            cfg.theme.menu_border,
        );
        let inner_inset = 1.0 * scale_f;
        let inner_w = w_px - inner_inset * 2.0;
        let inner_h = h_px - inner_inset * 2.0;
        if inner_w > 2.0 && inner_h > 2.0 {
            draw_inset_border(
                &mut pixmap,
                inner_inset,
                inner_inset,
                inner_w,
                inner_h,
                (radius_px - inner_inset).max(0.0),
                1.0 * scale_f,
                MENU_INNER_HIGHLIGHT,
            );
        }

        // Header icon (22x22) + bold class name + bottom fade separator
        draw_menu_header(
            &mut pixmap,
            cfg,
            menu,
            layout,
            app,
            icon_cache,
            text_engine,
            scale_f,
        );

        // Non-scroll separators
        for sep in &layout.separators {
            draw_fade_separator(
                &mut pixmap,
                sep.x * scale_f,
                sep.y * scale_f,
                sep.w * scale_f,
                sep.h * scale_f,
                0.2,
                0.8,
                cfg.theme.menu_separator,
            );
        }

        let has_app_icon = !app.icon.is_empty() || !menu.app_icon.is_empty();
        let row_icon_px = (16.0 * scale_f).round().max(1.0) as u32;
        let cached_row_icon = if has_app_icon {
            resolve_menu_icon(icon_cache, &app.class_name, &app.icon, &menu.app_icon, row_icon_px)
        } else {
            None
        };

        // Non-scrolled rows (Page 0, Page 1, and Page 2 back row)
        for (idx, row) in layout.rows.iter().enumerate() {
            if row.in_scroll_viewport {
                continue;
            }
            let is_hovered = menu.hovered_row == Some(idx);
            draw_menu_row(
                &mut pixmap,
                cfg,
                row,
                row.rect,
                is_hovered,
                has_app_icon,
                cached_row_icon.as_deref(),
                text_engine,
                scale_f,
            );
        }

        // Page 2 scrollable workspace rows clipped inside ws_viewport
        if let Some(vp) = layout.ws_viewport {
            let vp_x_px = (vp.x * scale_f).round();
            let vp_y_px = (vp.y * scale_f).round();
            let vp_w_px = (vp.w * scale_f).round().max(1.0) as u32;
            let vp_h_px = (vp.h * scale_f).round().max(1.0) as u32;

            if let Some(mut sub_pixmap) = Pixmap::new(vp_w_px, vp_h_px) {
                let mut sub_pm = sub_pixmap.as_mut();
                for (idx, row) in layout.rows.iter().enumerate() {
                    if !row.in_scroll_viewport {
                        continue;
                    }
                    let local_rect = FRect::new(
                        row.rect.x - vp.x,
                        row.rect.y - vp.y,
                        row.rect.w,
                        row.rect.h,
                    );
                    if local_rect.y + local_rect.h <= 0.0 || local_rect.y >= vp.h {
                        continue;
                    }
                    let is_hovered = menu.hovered_row == Some(idx);
                    draw_menu_row(
                        &mut sub_pm,
                        cfg,
                        row,
                        local_rect,
                        is_hovered,
                        has_app_icon,
                        cached_row_icon.as_deref(),
                        text_engine,
                        scale_f,
                    );
                }

                pixmap.draw_pixmap(
                    vp_x_px as i32,
                    vp_y_px as i32,
                    sub_pixmap.as_ref(),
                    &PixmapPaint::default(),
                    Transform::identity(),
                    None,
                );
            }

            if let Some(sb) = &layout.scrollbar {
                let track_r = (sb.track_rect.w * 0.5 * scale_f).max(0.5);
                if let Some(path) = rounded_rect_path(
                    sb.track_rect.x * scale_f,
                    sb.track_rect.y * scale_f,
                    sb.track_rect.w * scale_f,
                    sb.track_rect.h * scale_f,
                    track_r,
                ) {
                    let paint = solid_paint(SCROLLBAR_TRACK_COLOR);
                    pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
                }

                if let Some(path) = rounded_rect_path(
                    sb.thumb_rect.x * scale_f,
                    sb.thumb_rect.y * scale_f,
                    sb.thumb_rect.w * scale_f,
                    sb.thumb_rect.h * scale_f,
                    track_r,
                ) {
                    let paint = solid_paint(SCROLLBAR_THUMB_COLOR);
                    pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
                }
            }
        }
    }

    swizzle_rgba_to_bgra(buf);
}

#[allow(clippy::too_many_arguments)]
fn draw_menu_header(
    pixmap: &mut PixmapMut<'_>,
    cfg: &DockConfig,
    menu: &ContextMenuState,
    layout: &MenuLayout,
    app: &DockItem,
    icon_cache: &mut IconCache,
    text_engine: &mut TextEngine,
    scale: f32,
) {
    let hr = layout.header_rect;
    let has_icon = !app.icon.is_empty() || !menu.app_icon.is_empty();
    let mut drew_icon = false;

    if has_icon {
        let icon_px = (22.0 * scale).round().max(1.0) as u32;
        if let Some(src) =
            resolve_menu_icon(icon_cache, &app.class_name, &app.icon, &menu.app_icon, icon_px)
        {
            draw_scaled_icon(
                pixmap,
                src.as_ref(),
                (hr.x + 8.0) * scale,
                (hr.y + (hr.h - 22.0) * 0.5) * scale,
                22.0 * scale,
            );
            drew_icon = true;
        }
    }

    let text_x = if has_icon || drew_icon {
        hr.x + 8.0 + 22.0 + 10.0
    } else {
        hr.x + 10.0
    };
    let max_text_w = (hr.x + hr.w - 8.0 - text_x).max(1.0);
    let title = if app.class_name.is_empty() {
        menu.class_name.as_str()
    } else {
        app.class_name.as_str()
    };
    let style = TextStyle {
        family: &cfg.font_family,
        weight: FontWeight::Bold,
        font_size: MENU_HEADER_FONT_SIZE,
        color: cfg.theme.menu_text_color,
    };
    text_engine.draw_text(
        pixmap,
        title,
        style,
        text_x,
        hr.y,
        Some(max_text_w),
        false,
        hr.h,
        scale,
    );

    let sep = layout.header_sep_rect;
    draw_fade_separator(
        pixmap,
        sep.x * scale,
        sep.y * scale,
        sep.w * scale,
        sep.h * scale,
        0.15,
        0.85,
        cfg.theme.menu_separator,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_menu_row(
    pixmap: &mut PixmapMut<'_>,
    cfg: &DockConfig,
    row: &MenuRowLayout,
    rect: FRect,
    is_hovered: bool,
    has_app_icon: bool,
    cached_row_icon: Option<&Pixmap>,
    text_engine: &mut TextEngine,
    scale: f32,
) {
    if is_hovered {
        let hover_bg = if row.is_active {
            active_hover_tint(cfg.theme.menu_accent)
        } else {
            cfg.theme.menu_hover_bg
        };
        if let Some(path) = rounded_rect_path(
            rect.x * scale,
            rect.y * scale,
            rect.w * scale,
            rect.h * scale,
            MENU_ITEM_RADIUS * scale,
        ) {
            let paint = solid_paint(hover_bg);
            pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
        }
    }

    if row.is_active {
        let bar_h = (rect.h - 10.0).max(2.0);
        let bar_y = rect.y + (rect.h - bar_h) * 0.5;
        if let Some(path) = rounded_rect_path(
            rect.x * scale,
            bar_y * scale,
            2.5 * scale,
            bar_h * scale,
            1.5 * scale,
        ) {
            let paint = solid_paint(cfg.theme.menu_accent);
            pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
        }
    }

    if row.is_back {
        let back_style = TextStyle {
            family: &cfg.font_family,
            weight: FontWeight::Normal,
            font_size: MENU_CHEVRON_FONT_SIZE,
            color: cfg.theme.menu_accent,
        };
        text_engine.draw_text(
            pixmap,
            "‹",
            back_style,
            rect.x + 8.0,
            rect.y,
            None,
            false,
            rect.h,
            scale,
        );
    }

    if row.show_app_icon
        && has_app_icon
        && let Some(src) = cached_row_icon
    {
        let left_margin = if row.is_active { 12.0 } else { 8.0 };
        draw_scaled_icon(
            pixmap,
            src,
            (rect.x + left_margin) * scale,
            (rect.y + (rect.h - 16.0) * 0.5) * scale,
            16.0 * scale,
        );
    }

    let mut right_reserved = 12.0_f32;
    if let Some(rt) = &row.right_text {
        let (display_rt, is_chevron) = match rt.as_str() {
            ">" | "›" => ("›", true),
            "<" | "‹" => ("‹", true),
            other => (other, false),
        };
        let rt_font_size = if is_chevron {
            MENU_CHEVRON_FONT_SIZE
        } else {
            MENU_ITEM_FONT_SIZE
        };
        let rt_color = if is_chevron {
            cfg.theme.menu_accent
        } else {
            scale_alpha(row.text_color, 0.55)
        };
        let (rt_w, _) = text_engine.measure_line(
            display_rt,
            &cfg.font_family,
            FontWeight::Normal,
            rt_font_size,
        );
        let rt_x = rect.x + rect.w - 10.0 - rt_w;
        let rt_style = TextStyle {
            family: &cfg.font_family,
            weight: FontWeight::Normal,
            font_size: rt_font_size,
            color: rt_color,
        };
        text_engine.draw_text(
            pixmap,
            display_rt,
            rt_style,
            rt_x,
            rect.y,
            None,
            false,
            rect.h,
            scale,
        );
        right_reserved = 10.0 + rt_w + 4.0;
    }

    let left_pad = if row.is_back {
        22.0
    } else if row.show_app_icon && has_app_icon {
        32.0
    } else if row.is_active {
        14.0
    } else {
        12.0
    };
    let max_text_w = (rect.w - left_pad - right_reserved).max(1.0);
    let label_color = if row.is_bold {
        row.text_color
    } else {
        scale_alpha(row.text_color, 0.9)
    };
    let label_weight = if row.is_bold {
        FontWeight::Bold
    } else {
        FontWeight::Normal
    };
    let label_style = TextStyle {
        family: &cfg.font_family,
        weight: label_weight,
        font_size: MENU_ITEM_FONT_SIZE,
        color: label_color,
    };
    text_engine.draw_text(
        pixmap,
        &row.text,
        label_style,
        rect.x + left_pad,
        rect.y,
        Some(max_text_w),
        false,
        rect.h,
        scale,
    );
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
    let viewport_h = (visible_count as f32) * row_h
        + (visible_count.saturating_sub(1) as f32) * spacing;
    let content_h =
        (ws_count as f32) * row_h + (ws_count.saturating_sub(1) as f32) * spacing;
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

fn find_instance<'a>(app: &'a DockItem, window_id: &str) -> Option<&'a WindowInfo> {
    app.instances
        .iter()
        .find(|w| window_ids_match(&w.id, window_id))
}

fn hit_test_layout(layout: &MenuLayout, x: f64, y: f64) -> Option<usize> {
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

fn draw_scaled_icon(
    pixmap: &mut PixmapMut<'_>,
    src: &Pixmap,
    x_px: f32,
    y_px: f32,
    target_px: f32,
) {
    let sx = target_px / (src.width().max(1) as f32);
    let sy = target_px / (src.height().max(1) as f32);
    let transform = Transform::from_scale(sx, sy).post_translate(x_px, y_px);
    let paint = PixmapPaint {
        quality: FilterQuality::Bilinear,
        ..Default::default()
    };
    pixmap.draw_pixmap(0, 0, src.as_ref(), &paint, transform, None);
}

fn resolve_menu_icon(
    icon_cache: &mut IconCache,
    class_name: &str,
    app_icon: &str,
    menu_icon: &str,
    target_px: u32,
) -> Option<std::sync::Arc<Pixmap>> {
    icon_cache
        .get_for_class(class_name, target_px)
        .or_else(|| {
            if !app_icon.is_empty() && app_icon != class_name {
                icon_cache.get_by_name(app_icon, target_px)
            } else {
                None
            }
        })
        .or_else(|| {
            if !menu_icon.is_empty() && menu_icon != app_icon && menu_icon != class_name {
                icon_cache.get_by_name(menu_icon, target_px)
            } else {
                None
            }
        })
        .map(|cached| cached.pixmap)
}

fn sanitize_scale(scale: f64) -> f32 {
    if scale.is_finite() {
        (scale as f32).max(1.0)
    } else {
        1.0
    }
}

fn active_hover_tint(accent: Color) -> Color {
    if accent.a <= 64 {
        accent
    } else {
        let a = ((accent.a as f32) * 0.12).round().clamp(1.0, 255.0) as u8;
        Color::from_rgba(accent.r, accent.g, accent.b, a)
    }
}

fn scale_alpha(c: Color, factor: f32) -> Color {
    let a = ((c.a as f32) * factor).round().clamp(0.0, 255.0) as u8;
    Color::from_rgba(c.r, c.g, c.b, a)
}

fn solid_paint(color: Color) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(tiny_skia::Color::from_rgba8(
        color.r, color.g, color.b, color.a,
    ));
    paint.anti_alias = true;
    paint
}

#[allow(clippy::too_many_arguments)]
fn draw_inset_border(
    pixmap: &mut PixmapMut<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    stroke_w: f32,
    color: Color,
) {
    if stroke_w <= 0.0 || color.a == 0 {
        return;
    }
    let inset = stroke_w * 0.5;
    let bw = w - stroke_w;
    let bh = h - stroke_w;
    if bw <= 0.0 || bh <= 0.0 {
        return;
    }
    let border_r = (radius - inset).max(0.0);
    if let Some(border_path) = rounded_rect_path(x + inset, y + inset, bw, bh, border_r) {
        let paint = solid_paint(color);
        let stroke = Stroke {
            width: stroke_w,
            ..Default::default()
        };
        pixmap.stroke_path(&border_path, &paint, &stroke, Transform::identity(), None);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_fade_separator(
    pixmap: &mut PixmapMut<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    fade_in_stop: f32,
    fade_out_stop: f32,
    color: Color,
) {
    if w <= 1.0 || h <= 0.0 || color.a == 0 {
        return;
    }
    let Some(rect) = SkiaRect::from_xywh(x, y, w, h) else {
        return;
    };
    let mid_color = tiny_skia::Color::from_rgba8(color.r, color.g, color.b, color.a);
    let stops = vec![
        GradientStop::new(0.0, tiny_skia::Color::TRANSPARENT),
        GradientStop::new(fade_in_stop, mid_color),
        GradientStop::new(fade_out_stop, mid_color),
        GradientStop::new(1.0, tiny_skia::Color::TRANSPARENT),
    ];
    let Some(shader) = LinearGradient::new(
        Point::from_xy(x, y),
        Point::from_xy(x + w, y),
        stops,
        SpreadMode::Pad,
        Transform::identity(),
    ) else {
        return;
    };
    let mut paint = Paint {
        shader,
        anti_alias: false,
        ..Default::default()
    };
    paint.anti_alias = true;
    let path = PathBuilder::from_rect(rect);
    pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
}

fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, radius: f32) -> Option<Path> {
    if !x.is_finite() || !y.is_finite() || w <= 0.0 || h <= 0.0 {
        return None;
    }

    let r = radius.max(0.0).min(w * 0.5).min(h * 0.5);
    if r <= 0.001 {
        let rect = SkiaRect::from_xywh(x, y, w, h)?;
        return Some(PathBuilder::from_rect(rect));
    }

    let c = r * KAPPA;
    let right = x + w;
    let bottom = y + h;

    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(right - r, y);
    pb.cubic_to(right - r + c, y, right, y + r - c, right, y + r);
    pb.line_to(right, bottom - r);
    pb.cubic_to(right, bottom - r + c, right - r + c, bottom, right - r, bottom);
    pb.line_to(x + r, bottom);
    pb.cubic_to(x + r - c, bottom, x, bottom - r + c, x, bottom - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - c, x + r - c, y, x + r, y);
    pb.close();
    pb.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use snappy_icons::desktop::DesktopResolver;
    use snappy_icons::theme::IconThemeResolver;
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let path = std::env::temp_dir().join(format!(
                "snappy_dock_menu_{label}_{}_{}",
                std::process::id(),
                nanos
            ));
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn test_icon_cache(tmp: &TempDir) -> IconCache {
        let apps_dir = tmp.path.join("applications");
        let icons_dir = tmp.path.join("icons");
        let hicolor_svg_dir = icons_dir.join("hicolor/scalable/apps");
        fs::create_dir_all(&apps_dir).unwrap();
        fs::create_dir_all(&hicolor_svg_dir).unwrap();

        fs::write(
            icons_dir.join("hicolor/index.theme"),
            "[Icon Theme]\nDirectories=scalable/apps\n\n[scalable/apps]\nSize=128\nMinSize=1\nMaxSize=512\nType=Scalable\nContext=Applications\n",
        )
        .unwrap();

        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><rect x="2" y="2" width="28" height="28" fill="#44aaee"/></svg>"##;
        fs::write(hicolor_svg_dir.join("kitty.svg"), svg).unwrap();
        fs::write(
            apps_dir.join("kitty.desktop"),
            "[Desktop Entry]\nIcon=kitty\n",
        )
        .unwrap();

        let desktop = DesktopResolver::with_dirs(
            vec![apps_dir],
            BTreeMap::new(),
            "application-x-executable".to_string(),
        );
        let theme = IconThemeResolver::with_dirs(
            vec![icons_dir],
            Vec::new(),
            String::new(),
            "application-x-executable".to_string(),
        );
        IconCache::new(desktop, theme)
    }

    fn make_window(id: &str, title: &str, active: bool, floating: bool, fullscreen: bool) -> WindowInfo {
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

    fn make_app(is_pinned: bool, instances: Vec<WindowInfo>) -> DockItem {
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

    fn row_center(row: &MenuRowLayout) -> (f64, f64) {
        (
            (row.rect.x + row.rect.w * 0.5) as f64,
            (row.rect.y + row.rect.h * 0.5) as f64,
        )
    }

    #[test]
    fn tooltip_text_measure_clamp_and_render_bgra() {
        let cfg = DockConfig::default();
        let mut engine = TextEngine::new();

        assert_eq!(tooltip_text_for_item(&DisplayItem::Launcher), "Applications");
        let app = make_app(true, vec![make_window("0x1", "Terminal — zsh", true, false, false)]);
        assert_eq!(tooltip_text_for_item(&DisplayItem::App(app.clone())), "Terminal — zsh");

        let mut no_title = make_app(true, Vec::new());
        no_title.title.clear();
        assert_eq!(tooltip_text_for_item(&DisplayItem::App(no_title)), "kitty");

        let long_title = "A".repeat(200);
        let (w, h) = measure_tooltip(&cfg, &long_title, &mut engine);
        assert!(w <= TOOLTIP_MAX_WIDTH as u32);
        assert!(w >= 280, "expected ellipsized tooltip width near max, got {w}");
        assert!(h >= 20);

        for scale in [1.0_f64, 1.2_f64] {
            let (lw, lh) = measure_tooltip(&cfg, "Applications", &mut engine);
            let w_px = (lw as f64 * scale).round() as u32;
            let h_px = (lh as f64 * scale).round() as u32;
            let mut buf = vec![0u8; (w_px * h_px * 4) as usize];
            render_tooltip(&cfg, "Applications", &mut engine, scale, &mut buf, w_px, h_px);

            let expected_bg = cfg.theme.menu_bg.to_premultiplied_bgra();
            let center_idx = (((h_px / 2) * w_px + (w_px / 2)) * 4) as usize;
            assert!(buf[center_idx + 3] > 0);
            // At least one non-background text pixel inside the tooltip pill
            let has_non_bg = buf
                .as_chunks::<4>()
                .0
                .iter()
                .any(|px| px[3] > 0 && px != &expected_bg);
            assert!(has_non_bg, "expected border/text pixels at scale {scale}");
        }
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
            vec!["Window One", "Window Two", "Launch New", "Unpin", "Close All"]
        );
        assert!(layout0.rows[0].is_active);
        assert_eq!(layout0.rows[0].right_text.as_deref(), Some("›"));

        // Click second instance -> Page 1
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

        // Live state update changes labels from Tiling/Restore -> Floating/Maximize
        app.instances[1].floating = false;
        app.instances[1].fullscreen = false;
        assert!(menu.sync_with_app(&cfg, Some(&app), caps));
        let layout1_updated = menu.compute_layout(&cfg, &app, caps);
        let labels1_updated: Vec<&str> =
            layout1_updated.rows.iter().map(|r| r.text.as_str()).collect();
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

        // Click "Send to Workspace" -> Page 2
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

        // Back from Page 2 -> Page 1 -> Page 0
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
        let app = make_app(false, vec![make_window("0x1", "Only Window", true, false, false)]);

        // close_window = false hides Close on Page 0
        let mut no_close_caps = WmCapabilities::full();
        no_close_caps.close_window = false;
        let mut menu = ContextMenuState::new("DP-1".to_string(), 0, &app, &cfg, no_close_caps);
        let layout0 = menu.compute_layout(&cfg, &app, no_close_caps);
        let labels0: Vec<&str> = layout0.rows.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(labels0, vec!["Only Window", "Launch New", "Pin"]);

        // Pin click returns PinAndClose
        let (px, py) = row_center(&layout0.rows[2]);
        assert_eq!(
            menu.on_click(&cfg, &app, no_close_caps, px, py),
            MenuCommand::PinAndClose {
                class_name: "kitty".to_string(),
                icon: "kitty".to_string()
            }
        );

        // WmCapabilities::minimal() hides float, fullscreen, and move_to_workspace on Page 1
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
        let app = make_app(true, vec![make_window("0xabc", "Shell", true, false, false)]);

        let mut menu = ContextMenuState::new("DP-1".to_string(), 0, &app, &cfg, caps);
        menu.page = MenuPage::Workspaces {
            window_id: "0xabc".to_string(),
        };
        let layout_top = menu.compute_layout(&cfg, &app, caps);
        assert!(layout_top.scrollbar.is_some());
        assert_eq!(layout_top.ws_max_scroll, 160.0);

        let vp = layout_top.ws_viewport.unwrap();
        // Clicking Workspace 1 inside viewport at scroll 0
        let cmd_top = menu.on_click(
            &cfg,
            &app,
            caps,
            (vp.x + 20.0) as f64,
            (vp.y + 10.0) as f64,
        );
        assert_eq!(
            cmd_top,
            MenuCommand::DispatchAndClose(WindowAction::MoveToWorkspace {
                id: "0xabc".to_string(),
                workspace_id: 1,
            })
        );

        // Clicking below viewport must NOT hit offscreen Workspace 6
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

        // Scroll past bottom -> clamps to ws_max_scroll (160)
        assert!(menu.on_scroll(&cfg, &app, caps, 500.0));
        assert!((menu.ws_scroll_y - 160.0).abs() < 0.01);
        assert!(!menu.on_scroll(&cfg, &app, caps, 20.0));

        // Clicking bottom of viewport now hits Workspace 10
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

        // Remove 0x2 while 0x1 remains -> returns to Main
        app.instances.retain(|w| w.id != "0x2");
        assert!(menu.sync_with_app(&cfg, Some(&app), caps));
        assert_eq!(menu.page, MenuPage::Main);

        // App disappears completely -> returns false so popup closes
        assert!(!menu.sync_with_app(&cfg, None, caps));
    }

    #[test]
    fn pointer_motion_and_leave_update_hovered_row_cleanly() {
        let cfg = DockConfig::default();
        let caps = WmCapabilities::full();
        let app = make_app(
            true,
            vec![make_window("0x1", "Win 1", true, false, false)],
        );

        let mut menu = ContextMenuState::new("DP-1".to_string(), 0, &app, &cfg, caps);
        let layout = menu.compute_layout(&cfg, &app, caps);
        assert!(menu.hovered_row.is_none());

        let (x0, y0) = row_center(&layout.rows[0]);
        assert!(menu.on_pointer_motion(&layout, x0, y0));
        assert_eq!(menu.hovered_row, Some(0));
        // Same row motion returns false (no redraw)
        assert!(!menu.on_pointer_motion(&layout, x0 + 1.0, y0));

        // Moving to Launch New changes hovered_row
        let (x1, y1) = row_center(&layout.rows[1]);
        assert!(menu.on_pointer_motion(&layout, x1, y1));
        assert_eq!(menu.hovered_row, Some(1));

        // Pointer leave clears hovered_row
        assert!(menu.on_pointer_leave());
        assert!(menu.hovered_row.is_none());
        assert!(!menu.on_pointer_leave());
    }

    #[test]
    fn render_context_menu_all_three_pages_at_1x_and_1_2x_bgra() {
        let tmp = TempDir::new("menu_render");
        let mut icon_cache = test_icon_cache(&tmp);
        let mut text_engine = TextEngine::new();
        let cfg = DockConfig {
            workspace_count: 10,
            ..DockConfig::default()
        };
        let caps = WmCapabilities::full();
        let app = make_app(
            true,
            vec![
                make_window("0x1", "Shell — zsh", true, false, false),
                make_window("0x2", "htop", false, false, false),
            ],
        );

        let mut menu = ContextMenuState::new("DP-1".to_string(), 0, &app, &cfg, caps);

        for page in [
            MenuPage::Main,
            MenuPage::Instance {
                window_id: "0x1".to_string(),
            },
            MenuPage::Workspaces {
                window_id: "0x1".to_string(),
            },
        ] {
            menu.page = page.clone();
            if matches!(page, MenuPage::Workspaces { .. }) {
                menu.ws_scroll_y = 40.0;
            }
            let layout = menu.compute_layout(&cfg, &app, caps);
            menu.hovered_row = Some(0);

            for scale in [1.0_f64, 1.2_f64] {
                let w_px = (layout.width as f64 * scale).round() as u32;
                let h_px = (layout.height as f64 * scale).round() as u32;
                let mut buf = vec![0u8; (w_px * h_px * 4) as usize];

                render_context_menu(
                    &cfg,
                    &menu,
                    &layout,
                    &app,
                    &mut icon_cache,
                    &mut text_engine,
                    scale,
                    &mut buf,
                    w_px,
                    h_px,
                );

                let non_zero = buf.as_chunks::<4>().0.iter().filter(|px| px[3] > 0).count();
                assert!(non_zero > 500, "expected rendered menu pixels for {page:?} at {scale}");

                // Header icon center at logical (MENU_PADDING + 8 + 11, MENU_PADDING + 19) = (25, 25)
                let hx = (25.0 * scale).round() as u32;
                let hy = (25.0 * scale).round() as u32;
                let h_idx = ((hy * w_px + hx) * 4) as usize;
                // kitty.svg is #44aaee -> B > R in BGRA
                assert!(
                    buf[h_idx] > buf[h_idx + 2],
                    "expected BGRA swizzled blue-dominant header icon pixel at {scale}"
                );
            }
        }
    }
}
