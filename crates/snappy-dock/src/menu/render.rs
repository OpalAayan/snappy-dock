//! Pure-CPU `tiny-skia` rendering for hover tooltips and 3-page context menus.

use snappy_core::color::Color;
use snappy_core::config::{DockConfig, FontWeight};
use snappy_core::state::DockItem;
use snappy_icons::cache::IconCache;
use tiny_skia::{FillRule, FilterQuality, Pixmap, PixmapMut, PixmapPaint, Transform};

use super::layout::{
    MENU_RADIUS, MenuLayout, MenuRowLayout, TOOLTIP_FONT_SIZE, TOOLTIP_PAD_X, TOOLTIP_RADIUS,
};
use super::state::ContextMenuState;
use crate::layout::FRect;
use crate::render::{
    draw_fade_separator, draw_inset_border, rounded_rect_path, solid_paint, swizzle_rgba_to_bgra,
};
use crate::text::{TextEngine, TextStyle};

const MENU_ITEM_RADIUS: f32 = 6.0;
const MENU_ITEM_FONT_SIZE: f32 = 13.0;
const MENU_HEADER_FONT_SIZE: f32 = 13.0;
const MENU_CHEVRON_FONT_SIZE: f32 = 16.0;
const MENU_INNER_HIGHLIGHT: Color = Color::from_rgba(255, 255, 255, 8);
const SCROLLBAR_TRACK_COLOR: Color = Color::from_rgba(255, 255, 255, 10);
const SCROLLBAR_THUMB_COLOR: Color = Color::from_rgba(255, 255, 255, 38);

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
            pixmap.fill_path(
                &bg_path,
                &paint,
                FillRule::Winding,
                Transform::identity(),
                None,
            );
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

        if let Some(bg_path) = rounded_rect_path(0.0, 0.0, w_px, h_px, radius_px) {
            let paint = solid_paint(cfg.theme.menu_bg);
            pixmap.fill_path(
                &bg_path,
                &paint,
                FillRule::Winding,
                Transform::identity(),
                None,
            );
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
            resolve_menu_icon(
                icon_cache,
                &app.class_name,
                &app.icon,
                &menu.app_icon,
                row_icon_px,
            )
        } else {
            None
        };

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
                    let local_rect =
                        FRect::new(row.rect.x - vp.x, row.rect.y - vp.y, row.rect.w, row.rect.h);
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
                    pixmap.fill_path(
                        &path,
                        &paint,
                        FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
                }

                if let Some(path) = rounded_rect_path(
                    sb.thumb_rect.x * scale_f,
                    sb.thumb_rect.y * scale_f,
                    sb.thumb_rect.w * scale_f,
                    sb.thumb_rect.h * scale_f,
                    track_r,
                ) {
                    let paint = solid_paint(SCROLLBAR_THUMB_COLOR);
                    pixmap.fill_path(
                        &path,
                        &paint,
                        FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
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
        if let Some(src) = resolve_menu_icon(
            icon_cache,
            &app.class_name,
            &app.icon,
            &menu.app_icon,
            icon_px,
        ) {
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
            pixmap.fill_path(
                &path,
                &paint,
                FillRule::Winding,
                Transform::identity(),
                None,
            );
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
            pixmap.fill_path(
                &path,
                &paint,
                FillRule::Winding,
                Transform::identity(),
                None,
            );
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
            pixmap, display_rt, rt_style, rt_x, rect.y, None, false, rect.h, scale,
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
        (scale as f32).max(0.5)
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

#[cfg(test)]
mod tests {
    use super::super::layout::{TOOLTIP_MAX_WIDTH, measure_tooltip, tooltip_text_for_item};
    use super::super::state::MenuPage;
    use super::super::state::test_helpers::{make_app, make_window};
    use super::*;
    use crate::layout::DisplayItem;
    use snappy_core::wm_types::WmCapabilities;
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

    #[test]
    fn tooltip_text_measure_clamp_and_render_bgra() {
        let cfg = DockConfig::default();
        let mut engine = TextEngine::new();

        assert_eq!(
            tooltip_text_for_item(&DisplayItem::Launcher),
            "Applications"
        );
        let app = make_app(
            true,
            vec![make_window("0x1", "Terminal — zsh", true, false, false)],
        );
        assert_eq!(
            tooltip_text_for_item(&DisplayItem::App(app.clone())),
            "Terminal — zsh"
        );

        let mut no_title = make_app(true, Vec::new());
        no_title.title.clear();
        assert_eq!(tooltip_text_for_item(&DisplayItem::App(no_title)), "kitty");

        let long_title = "A".repeat(200);
        let (w, h) = measure_tooltip(&cfg, &long_title, &mut engine);
        assert!(w <= TOOLTIP_MAX_WIDTH as u32);
        assert!(
            w >= 280,
            "expected ellipsized tooltip width near max, got {w}"
        );
        assert!(h >= 20);

        for scale in [1.0_f64, 1.2_f64] {
            let (lw, lh) = measure_tooltip(&cfg, "Applications", &mut engine);
            let w_px = (lw as f64 * scale).round() as u32;
            let h_px = (lh as f64 * scale).round() as u32;
            let mut buf = vec![0u8; (w_px * h_px * 4) as usize];
            render_tooltip(
                &cfg,
                "Applications",
                &mut engine,
                scale,
                &mut buf,
                w_px,
                h_px,
            );

            let expected_bg = cfg.theme.menu_bg.to_premultiplied_bgra();
            let center_idx = (((h_px / 2) * w_px + (w_px / 2)) * 4) as usize;
            assert!(buf[center_idx + 3] > 0);
            let has_non_bg = buf
                .as_chunks::<4>()
                .0
                .iter()
                .any(|px| px[3] > 0 && px != &expected_bg);
            assert!(has_non_bg, "expected border/text pixels at scale {scale}");
        }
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
                assert!(
                    non_zero > 500,
                    "expected rendered menu pixels for {page:?} at {scale}"
                );

                let hx = (25.0 * scale).round() as u32;
                let hy = (25.0 * scale).round() as u32;
                let h_idx = ((hy * w_px + hx) * 4) as usize;
                assert!(
                    buf[h_idx] > buf[h_idx + 2],
                    "expected BGRA swizzled blue-dominant header icon pixel at {scale}"
                );
            }
        }
    }
}
