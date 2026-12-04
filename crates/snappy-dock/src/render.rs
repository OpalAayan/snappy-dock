//! Pure CPU `tiny-skia` static dock renderer.
//!
//! Renders the dock background pill, optional border, hover highlights,
//! launcher 9-dot grid, cached application icons, and running-instance dot
//! indicators into a caller-provided buffer, then swizzles RGBA -> BGRA for
//! Wayland `wl_shm` (`ARGB8888` on little-endian).

use snappy_core::color::Color;
use snappy_core::config::{DockConfig, DockMode};
use snappy_icons::cache::IconCache;
use tiny_skia::{
    FillRule, FilterQuality, Paint, Path, PathBuilder, PixmapMut, PixmapPaint, Rect as SkiaRect,
    Stroke, Transform,
};

use crate::layout::{DisplayItem, DockLayout, FRect, ItemLayout};
use crate::snappy::SnappyAnimator;
use crate::text::{TextEngine, TextStyle};

/// Returns `true` when `launcher_icon` selects the default 9-dot grid instead of text/glyph.
pub fn uses_default_launcher_dots(launcher_icon: &str) -> bool {
    matches!(
        launcher_icon.trim().to_ascii_lowercase().as_str(),
        "" | "0" | "none" | "auto" | "dots"
    )
}

/// Standard cubic-Bezier circle approximation factor `4 * (sqrt(2) - 1) / 3`.
const KAPPA: f32 = 0.552_284_8;

/// Alpha for overflow dot (`Theme.qml::dotSmall` 0.25 * 0.6 opacity = 0.15 ≈ 38/255).
const OVERFLOW_DOT_COLOR: Color = Color::from_rgba(255, 255, 255, 38);

/// Swizzles a premultiplied RGBA pixel buffer in-place to premultiplied BGRA
/// (`wl_shm::Format::Argb8888` on little-endian).
pub fn swizzle_rgba_to_bgra(buf: &mut [u8]) {
    for px in buf.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
}

/// Renders the complete static dock into `buf` (`width_px * height_px * 4` bytes)
/// and converts the output to premultiplied BGRA.
#[allow(clippy::too_many_arguments)]
pub fn render_dock(
    cfg: &DockConfig,
    layout: &DockLayout,
    hovered_index: Option<usize>,
    icon_cache: &mut IconCache,
    buffer_scale: f64,
    buf: &mut [u8],
    width_px: u32,
    height_px: u32,
) {
    let pill = FRect::new(
        layout.pill_rect.x as f32,
        layout.pill_rect.y as f32,
        layout.pill_rect.width as f32,
        layout.pill_rect.height as f32,
    );
    render_with_geometry(
        cfg,
        layout,
        pill,
        None,
        (0.0, 0.0),
        hovered_index,
        icon_cache,
        None,
        buffer_scale,
        buf,
        width_px,
        height_px,
    );
}

/// Renders the dock using animated Snappy geometry, painter's z-order (`animator.z_order()`),
/// single-rasterization cached icons sized at `1.0 + magnification`, and in-buffer `slide_offset`.
///
/// When `skip_draw_hidden` is `true`, clears `buf` to transparent and returns immediately.
#[allow(clippy::too_many_arguments)]
pub fn render_dock_animated(
    cfg: &DockConfig,
    layout: &DockLayout,
    animator: &SnappyAnimator,
    slide_offset: (f32, f32),
    skip_draw_hidden: bool,
    hovered_index: Option<usize>,
    icon_cache: &mut IconCache,
    text_engine: Option<&mut TextEngine>,
    buffer_scale: f64,
    buf: &mut [u8],
    width_px: u32,
    height_px: u32,
) {
    if skip_draw_hidden {
        buf.fill(0);
        return;
    }

    let use_anim = animator.animated_items().len() == layout.items.len()
        && animator.z_order().len() == layout.items.len();
    let pill = if use_anim {
        animator.animated_pill_rect()
    } else {
        FRect::new(
            layout.pill_rect.x as f32,
            layout.pill_rect.y as f32,
            layout.pill_rect.width as f32,
            layout.pill_rect.height as f32,
        )
    };
    render_with_geometry(
        cfg,
        layout,
        pill,
        use_anim.then_some(animator),
        slide_offset,
        hovered_index,
        icon_cache,
        text_engine,
        buffer_scale,
        buf,
        width_px,
        height_px,
    );
}

#[allow(clippy::too_many_arguments)]
fn render_with_geometry(
    cfg: &DockConfig,
    layout: &DockLayout,
    pill_frect: FRect,
    animator: Option<&SnappyAnimator>,
    slide_offset: (f32, f32),
    hovered_index: Option<usize>,
    icon_cache: &mut IconCache,
    mut text_engine: Option<&mut TextEngine>,
    buffer_scale: f64,
    buf: &mut [u8],
    width_px: u32,
    height_px: u32,
) {
    buf.fill(0);

    if width_px == 0 || height_px == 0 || pill_frect.w <= 0.0 || pill_frect.h <= 0.0 {
        return;
    }

    let scale = if buffer_scale.is_finite() {
        (buffer_scale as f32).max(1.0)
    } else {
        1.0
    };
    let (sx, sy) = slide_offset;
    let is_sliding = sx.abs() > 0.001 || sy.abs() > 0.001;
    let shifted_pill = FRect::new(
        pill_frect.x + sx,
        pill_frect.y + sy,
        pill_frect.w,
        pill_frect.h,
    );

    {
        let Some(mut pixmap) = PixmapMut::from_bytes(buf, width_px, height_px) else {
            tracing::warn!(
                width_px,
                height_px,
                buf_len = buf.len(),
                "Failed to wrap shm buffer as tiny-skia PixmapMut"
            );
            return;
        };

        draw_pill_background(
            &mut pixmap,
            cfg,
            shifted_pill,
            width_px,
            height_px,
            scale,
            is_sliding,
        );

        let max_scale = if cfg.mode == DockMode::Snappy {
            1.0 + cfg.magnification.clamp(0.0, 2.0)
        } else {
            1.0
        };
        let target_px = IconCache::target_pixel_size(cfg.icon_size, max_scale, scale as f64);

        if let Some(anim) = animator {
            let anim_items = anim.animated_items();
            for &idx in anim.z_order() {
                let item_layout = &layout.items[idx];
                let anim_item = &anim_items[idx];
                let is_hovered = hovered_index == Some(idx);
                let bg = FRect::new(
                    anim_item.icon_bg_rect.x + sx,
                    anim_item.icon_bg_rect.y + sy,
                    anim_item.icon_bg_rect.w,
                    anim_item.icon_bg_rect.h,
                );
                let ic = FRect::new(
                    anim_item.icon_rect.x + sx,
                    anim_item.icon_rect.y + sy,
                    anim_item.icon_rect.w,
                    anim_item.icon_rect.h,
                );
                let dot_offset = (anim_item.dot_offset.0 + sx, anim_item.dot_offset.1 + sy);
                draw_item(
                    &mut pixmap,
                    cfg,
                    item_layout,
                    bg,
                    ic,
                    dot_offset,
                    anim_item.scale,
                    is_hovered,
                    icon_cache,
                    text_engine.as_deref_mut(),
                    target_px,
                    scale,
                );
            }
        } else {
            for (idx, item_layout) in layout.items.iter().enumerate() {
                let is_hovered = hovered_index == Some(idx);
                let bg = FRect::new(
                    item_layout.icon_bg_rect.x as f32 + sx,
                    item_layout.icon_bg_rect.y as f32 + sy,
                    item_layout.icon_bg_rect.width as f32,
                    item_layout.icon_bg_rect.height as f32,
                );
                let ic = FRect::new(
                    item_layout.icon_rect.x as f32 + sx,
                    item_layout.icon_rect.y as f32 + sy,
                    item_layout.icon_rect.width as f32,
                    item_layout.icon_rect.height as f32,
                );
                draw_item(
                    &mut pixmap,
                    cfg,
                    item_layout,
                    bg,
                    ic,
                    (sx, sy),
                    1.0,
                    is_hovered,
                    icon_cache,
                    text_engine.as_deref_mut(),
                    target_px,
                    scale,
                );
            }
        }
    }

    swizzle_rgba_to_bgra(buf);
}

fn draw_pill_background(
    pixmap: &mut PixmapMut<'_>,
    cfg: &DockConfig,
    pill: FRect,
    width_px: u32,
    height_px: u32,
    scale: f32,
    is_sliding: bool,
) {
    let (pill_x, pill_y, pill_w, pill_h) = if is_sliding {
        (
            pill.x * scale,
            pill.y * scale,
            (pill.w * scale).max(0.0),
            (pill.h * scale).max(0.0),
        )
    } else {
        let max_w = width_px as f32;
        let max_h = height_px as f32;
        let x = (pill.x * scale).clamp(0.0, max_w);
        let y = (pill.y * scale).clamp(0.0, max_h);
        let w = (pill.w * scale).min(max_w - x).max(0.0);
        let h = (pill.h * scale).min(max_h - y).max(0.0);
        (x, y, w, h)
    };
    if pill_w <= 0.0 || pill_h <= 0.0 {
        return;
    }

    let radius = if cfg.full_width {
        0.0
    } else {
        (cfg.theme.radius as f32 * scale).min(pill_w.min(pill_h) * 0.5)
    };

    if let Some(bg_path) = rounded_rect_path(pill_x, pill_y, pill_w, pill_h, radius) {
        let paint = solid_paint(cfg.theme.bg);
        pixmap.fill_path(
            &bg_path,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }

    if cfg.theme.border_width > 0 && cfg.theme.border_color.a > 0 {
        let border_w = cfg.theme.border_width as f32 * scale;
        let inset = border_w * 0.5;
        let bw = pill_w - border_w;
        let bh = pill_h - border_w;
        if bw > 0.0 && bh > 0.0 {
            let border_r = (radius - inset).max(0.0);
            if let Some(border_path) =
                rounded_rect_path(pill_x + inset, pill_y + inset, bw, bh, border_r)
            {
                let paint = solid_paint(cfg.theme.border_color);
                let stroke = Stroke {
                    width: border_w,
                    ..Default::default()
                };
                pixmap.stroke_path(&border_path, &paint, &stroke, Transform::identity(), None);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_item(
    pixmap: &mut PixmapMut<'_>,
    cfg: &DockConfig,
    item_layout: &ItemLayout,
    icon_bg_frect: FRect,
    icon_frect: FRect,
    dot_offset: (f32, f32),
    item_scale: f32,
    is_hovered: bool,
    icon_cache: &mut IconCache,
    text_engine: Option<&mut TextEngine>,
    target_px: u32,
    scale: f32,
) {
    let bg_x = icon_bg_frect.x * scale;
    let bg_y = icon_bg_frect.y * scale;
    let bg_w = icon_bg_frect.w * scale;
    let bg_h = icon_bg_frect.h * scale;

    if is_hovered {
        draw_hover_highlight(
            pixmap,
            cfg,
            item_layout,
            bg_x,
            bg_y,
            bg_w,
            bg_h,
            item_scale,
            scale,
        );
    }

    match &item_layout.item {
        DisplayItem::Launcher => {
            let dot_color = if is_hovered {
                cfg.theme.accent
            } else {
                cfg.theme.text_color
            };
            let custom_glyph = cfg.launcher_icon.trim();
            if !uses_default_launcher_dots(custom_glyph)
                && let Some(te) = text_engine
            {
                let base_size = if cfg.launcher_icon_size > 0 {
                    cfg.launcher_icon_size
                } else {
                    cfg.icon_size + 2
                };
                let glyph_size = (base_size as f32 * item_scale).max(1.0);
                let style = TextStyle {
                    family: &cfg.font_family,
                    weight: cfg.font_weight,
                    font_size: glyph_size,
                    color: dot_color,
                };
                te.draw_text(
                    pixmap,
                    custom_glyph,
                    style,
                    icon_bg_frect.x,
                    icon_bg_frect.y,
                    Some(icon_bg_frect.w),
                    true,
                    icon_bg_frect.h,
                    scale,
                );
            } else {
                draw_launcher_grid(
                    pixmap,
                    cfg,
                    bg_x,
                    bg_y,
                    bg_w,
                    bg_h,
                    item_scale,
                    scale,
                    dot_color,
                );
            }
        }
        DisplayItem::App(app) => {
            let cached = icon_cache.get_for_class(&app.class_name, target_px).or_else(|| {
                if !app.icon.is_empty() && app.icon != app.class_name {
                    icon_cache.get_by_name(&app.icon, target_px)
                } else {
                    None
                }
            });

            if let Some(cached) = cached {
                let src = cached.pixmap.as_ref();
                let icon_x = icon_frect.x * scale;
                let icon_y = icon_frect.y * scale;
                let icon_w = (icon_frect.w * scale).max(1.0);
                let icon_h = (icon_frect.h * scale).max(1.0);
                let sx = icon_w / (src.width().max(1) as f32);
                let sy = icon_h / (src.height().max(1) as f32);
                let transform = Transform::from_scale(sx, sy).post_translate(icon_x, icon_y);
                let paint = PixmapPaint {
                    quality: FilterQuality::Bilinear,
                    ..Default::default()
                };
                pixmap.draw_pixmap(0, 0, src.as_ref(), &paint, transform, None);
            }
        }
    }

    draw_dots(pixmap, cfg, item_layout, dot_offset, scale);
}

#[allow(clippy::too_many_arguments)]
fn draw_hover_highlight(
    pixmap: &mut PixmapMut<'_>,
    cfg: &DockConfig,
    item_layout: &ItemLayout,
    bg_x: f32,
    bg_y: f32,
    bg_w: f32,
    bg_h: f32,
    item_scale: f32,
    scale: f32,
) {
    match &item_layout.item {
        DisplayItem::Launcher => {
            if !cfg.launcher_hover_bg {
                return;
            }
            let (hx, hy, hw, hh) = if cfg.launcher_hover_bg_size > 0 {
                let sz = cfg.launcher_hover_bg_size as f32 * item_scale * scale;
                (bg_x + (bg_w - sz) * 0.5, bg_y + (bg_h - sz) * 0.5, sz, sz)
            } else {
                (bg_x, bg_y, bg_w, bg_h)
            };
            let radius = (hw.min(hh) * 0.22).round();
            if let Some(path) = rounded_rect_path(hx, hy, hw, hh, radius) {
                let paint = solid_paint(cfg.theme.launcher_hover_bg);
                pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }
        DisplayItem::App(app) => {
            if !cfg.icon_hover_bg {
                return;
            }
            let base = cfg.theme.icon_hover_bg;
            let color = if app.is_active {
                let boosted_a = (base.a as f32 * 1.6).round().min(255.0) as u8;
                Color::from_rgba(base.r, base.g, base.b, boosted_a)
            } else {
                base
            };
            let radius = (bg_w.min(bg_h) * 0.22).round();
            if let Some(path) = rounded_rect_path(bg_x, bg_y, bg_w, bg_h, radius) {
                let paint = solid_paint(color);
                pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_launcher_grid(
    pixmap: &mut PixmapMut<'_>,
    cfg: &DockConfig,
    bg_x: f32,
    bg_y: f32,
    bg_w: f32,
    bg_h: f32,
    item_scale: f32,
    scale: f32,
    color: Color,
) {
    let lsize = if cfg.launcher_icon_size > 0 {
        cfg.launcher_icon_size as f32
    } else {
        cfg.icon_size as f32
    };
    let d_size = (lsize / 5.0).round().max(2.0) * item_scale * scale;
    let gap = (lsize / 8.0).round().max(1.0) * item_scale * scale;
    let total = d_size * 3.0 + gap * 2.0;
    let start_x = bg_x + (bg_w - total) * 0.5;
    let start_y = bg_y + (bg_h - total) * 0.5;
    let r = d_size * 0.5;
    let paint = solid_paint(color);

    for row in 0..3 {
        for col in 0..3 {
            let cx = start_x + (col as f32) * (d_size + gap) + r;
            let cy = start_y + (row as f32) * (d_size + gap) + r;
            if let Some(circle) = PathBuilder::from_circle(cx, cy, r) {
                pixmap.fill_path(
                    &circle,
                    &paint,
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
        }
    }
}

fn draw_dots(
    pixmap: &mut PixmapMut<'_>,
    cfg: &DockConfig,
    item_layout: &ItemLayout,
    dot_offset: (f32, f32),
    scale: f32,
) {
    for dot in &item_layout.dots {
        let dx = (dot.rect.x + dot_offset.0) * scale;
        let dy = (dot.rect.y + dot_offset.1) * scale;
        let dw = dot.rect.w * scale;
        let dh = dot.rect.h * scale;
        let radius = dw.min(dh) * 0.5;
        let color = if dot.is_overflow {
            OVERFLOW_DOT_COLOR
        } else if dot.is_active {
            cfg.theme.dot_active
        } else {
            cfg.theme.dot_running
        };
        if let Some(path) = rounded_rect_path(dx, dy, dw, dh, radius) {
            let paint = solid_paint(color);
            pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
        }
    }
}

fn solid_paint(color: Color) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(tiny_skia::Color::from_rgba8(
        color.r, color.g, color.b, color.a,
    ));
    paint.anti_alias = true;
    paint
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
    use crate::layout::DockLayout;
    use snappy_core::state::{DockItem, WindowInfo};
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
                "snappy_dock_render_{label}_{}_{}",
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

        let red_svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><rect x="2" y="2" width="28" height="28" fill="#ff0000"/></svg>"##;
        fs::write(hicolor_svg_dir.join("kitty.svg"), red_svg).unwrap();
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

    fn make_app(class_name: &str, active: bool, count: usize) -> DockItem {
        let instances = (0..count)
            .map(|i| WindowInfo {
                id: format!("0x{i}"),
                class_name: class_name.to_string(),
                title: class_name.to_string(),
                icon: class_name.to_string(),
                active: active && i == 0,
                ..WindowInfo::default()
            })
            .collect();
        DockItem {
            class_name: class_name.to_string(),
            icon: class_name.to_string(),
            title: class_name.to_string(),
            primary_window_id: (count > 0).then(|| "0x0".to_string()),
            is_pinned: true,
            is_active: active,
            instances,
        }
    }

    #[test]
    fn swizzle_rgba_to_bgra_swaps_r_and_b_in_place() {
        let mut buf = [10, 20, 30, 40, 255, 128, 0, 200];
        swizzle_rgba_to_bgra(&mut buf);
        assert_eq!(buf, [30, 20, 10, 40, 0, 128, 255, 200]);
    }

    #[test]
    fn render_dock_zero_sized_or_empty_is_safe_and_cleared() {
        let tmp = TempDir::new("empty");
        let mut cache = test_icon_cache(&tmp);
        let cfg = DockConfig::default();
        let empty_layout = DockLayout::compute(&cfg, Vec::new(), None);

        let mut buf = vec![0xAA; 16];
        render_dock(&cfg, &empty_layout, None, &mut cache, 1.0, &mut buf, 2, 2);
        assert!(buf.iter().all(|&b| b == 0));

        // Zero dimensions do not panic
        render_dock(&cfg, &empty_layout, None, &mut cache, 1.0, &mut [], 0, 0);
    }

    #[test]
    fn render_dock_draws_pill_launcher_icon_dots_and_swizzles_bgra() {
        let tmp = TempDir::new("full");
        let mut cache = test_icon_cache(&tmp);
        let mut cfg = DockConfig::default();
        cfg.theme.bg = Color::from_rgba(10, 20, 30, 255);
        cfg.theme.border_width = 0;
        cfg.theme.radius = 0;

        let items = vec![
            DisplayItem::Launcher,
            DisplayItem::App(make_app("kitty", true, 1)),
        ];
        let layout = DockLayout::compute(&cfg, items, None);
        let w = layout.surface_width;
        let h = layout.surface_height;
        let mut buf = vec![0u8; (w * h * 4) as usize];

        render_dock(&cfg, &layout, Some(0), &mut cache, 1.0, &mut buf, w, h);

        // Background corner pixel (0,0) with radius=0 should be BGRA of RGB(10, 20, 30) -> [30, 20, 10, 255]
        assert_eq!(&buf[0..4], &[30, 20, 10, 255]);

        // Inside the red kitty icon center: icon_rect is at (71, 11, 48, 48) -> center (95, 35)
        let icon_center_idx = ((35 * w + 95) * 4) as usize;
        // Pure red #ff0000 swizzled to BGRA -> [0, 0, 255, 255]
        assert_eq!(&buf[icon_center_idx..icon_center_idx + 4], &[0, 0, 255, 255]);

        // Inside the active dot pill of kitty: rect (88, 67, 14, 4) -> pixel (95, 69)
        let dot_idx = ((69 * w + 95) * 4) as usize;
        let expected_dot_bgra = cfg.theme.dot_active.to_premultiplied_bgra();
        assert_eq!(&buf[dot_idx..dot_idx + 4], &expected_dot_bgra);
    }

    #[test]
    fn render_dock_scales_to_fractional_hidpi_buffer_scale() {
        let tmp = TempDir::new("hidpi");
        let mut cache = test_icon_cache(&tmp);
        let mut cfg = DockConfig::default();
        cfg.theme.bg = Color::from_rgba(0, 0, 0, 255);
        cfg.theme.border_width = 0;
        cfg.theme.radius = 0;

        let items = vec![DisplayItem::App(make_app("kitty", false, 1))];
        let layout = DockLayout::compute(&cfg, items, None);
        let scale = 1.5_f64;
        let w_px = (layout.surface_width as f64 * scale).round() as u32;
        let h_px = (layout.surface_height as f64 * scale).round() as u32;
        let mut buf = vec![0u8; (w_px * h_px * 4) as usize];

        render_dock(&cfg, &layout, None, &mut cache, scale, &mut buf, w_px, h_px);

        // kitty icon_rect logical center: (11 + 24, 11 + 24) = (35, 35) -> physical (52, 52)
        let idx = ((52 * w_px + 52) * 4) as usize;
        assert_eq!(&buf[idx..idx + 4], &[0, 0, 255, 255]);
    }

    #[test]
    fn render_dock_hover_changes_pixels_when_hovered() {
        let tmp = TempDir::new("hover");
        let mut cache = test_icon_cache(&tmp);
        let cfg = DockConfig::default();
        let items = vec![DisplayItem::Launcher];
        let layout = DockLayout::compute(&cfg, items, None);
        let w = layout.surface_width;
        let h = layout.surface_height;

        let mut unhovered = vec![0u8; (w * h * 4) as usize];
        let mut hovered = vec![0u8; (w * h * 4) as usize];

        render_dock(&cfg, &layout, None, &mut cache, 1.0, &mut unhovered, w, h);
        render_dock(&cfg, &layout, Some(0), &mut cache, 1.0, &mut hovered, w, h);

        assert_ne!(unhovered, hovered);
    }

    #[test]
    fn render_dock_draws_border_and_overflow_dots() {
        let tmp = TempDir::new("border_overflow");
        let mut cache = test_icon_cache(&tmp);
        let mut cfg = DockConfig::default();
        cfg.theme.bg = Color::from_rgba(0, 0, 0, 255);
        cfg.theme.border_color = Color::from_rgba(0, 255, 0, 255);
        cfg.theme.border_width = 2;
        cfg.theme.radius = 0;

        let items = vec![DisplayItem::App(make_app("kitty", false, 3))];
        let layout = DockLayout::compute(&cfg, items, None);
        let w = layout.surface_width;
        let h = layout.surface_height;
        let mut buf = vec![0u8; (w * h * 4) as usize];

        render_dock(&cfg, &layout, Some(0), &mut cache, 1.0, &mut buf, w, h);

        // Border pixel along top edge (x = w/2, y = 0) should be green in BGRA: [0, 255, 0, 255]
        let top_mid = ((w / 2) * 4) as usize;
        assert_eq!(&buf[top_mid..top_mid + 4], &[0, 255, 0, 255]);

        // Overflow 3rd dot exists and renders over black background (non-zero pixel at its center)
        let overflow_dot = &layout.items[0].dots[2];
        assert!(overflow_dot.is_overflow);
        let dx = (overflow_dot.rect.x + overflow_dot.rect.w * 0.5).floor() as u32;
        let dy = (overflow_dot.rect.y + overflow_dot.rect.h * 0.5).floor() as u32;
        let dot_idx = ((dy * w + dx) * 4) as usize;
        assert!(buf[dot_idx] > 0 && buf[dot_idx + 1] > 0 && buf[dot_idx + 2] > 0);
    }

    #[test]
    fn snappy_hover_sweep_never_re_rasterizes_and_renders_fractional_scales() {
        let tmp = TempDir::new("snappy_sweep");
        let mut cache = test_icon_cache(&tmp);
        let cfg = DockConfig {
            mode: DockMode::Snappy,
            magnification: 0.78,
            spread: 3,
            rise_spacing: 0.8,
            ..DockConfig::default()
        };
        let items = vec![
            DisplayItem::Launcher,
            DisplayItem::App(make_app("kitty", true, 1)),
        ];
        let layout = DockLayout::compute(&cfg, items, None);
        let mut animator = SnappyAnimator::with_capacity(layout.items.len());
        animator.sync_layout(&cfg, &layout);

        for scale in [1.20, 1.50, 2.00] {
            let w_px = (layout.surface_width as f64 * scale).round() as u32;
            let h_px = (layout.surface_height as f64 * scale).round() as u32;
            let mut buf = vec![0u8; (w_px * h_px * 4) as usize];
            let pill = layout.pill_rect;
            let hy = pill.y as f64 + pill.height as f64 * 0.4;

            for step in 0..50 {
                let hx = pill.x as f64 + (step as f64 / 49.0) * pill.width as f64;
                let _ = animator.on_pointer_motion(&cfg, &layout, hx, hy);
                let _ = animator.step(&cfg, &layout, 1.0 / 120.0);
                render_dock_animated(
                    &cfg,
                    &layout,
                    &animator,
                    (0.0, 0.0),
                    false,
                    Some(1),
                    &mut cache,
                    None,
                    scale,
                    &mut buf,
                    w_px,
                    h_px,
                );
            }
        }

        // Only 1 rasterization per unique (kitty, scale) target size across 150 frames!
        assert_eq!(cache.rasterize_count(), 3);
    }

    #[test]
    fn z_order_draws_larger_magnified_icon_over_smaller_neighbor() {
        let tmp = TempDir::new("z_order");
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
        let red_svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><rect x="0" y="0" width="32" height="32" fill="#ff0000"/></svg>"##;
        let blue_svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><rect x="0" y="0" width="32" height="32" fill="#0000ff"/></svg>"##;
        fs::write(hicolor_svg_dir.join("redapp.svg"), red_svg).unwrap();
        fs::write(hicolor_svg_dir.join("blueapp.svg"), blue_svg).unwrap();
        fs::write(apps_dir.join("redapp.desktop"), "[Desktop Entry]\nIcon=redapp\n").unwrap();
        fs::write(apps_dir.join("blueapp.desktop"), "[Desktop Entry]\nIcon=blueapp\n").unwrap();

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
        let mut cache = IconCache::new(desktop, theme);

        let cfg = DockConfig {
            mode: DockMode::Snappy,
            launcher_pos: snappy_core::config::LauncherPos::None,
            magnification: 1.0,
            spread: 1,
            rise_spacing: 0.0,
            icon_spacing: 0,
            icon_size: 48,
            ..DockConfig::default()
        };
        let items = vec![
            DisplayItem::App(make_app("redapp", false, 0)),
            DisplayItem::App(make_app("blueapp", false, 0)),
        ];
        let layout = DockLayout::compute(&cfg, items, None);
        let mut animator = SnappyAnimator::with_capacity(2);
        animator.sync_layout(&cfg, &layout);

        // Hover directly on redapp (index 0) so redapp grows > blueapp and overlaps into blueapp's space.
        let r0 = layout.items[0].icon_bg_rect;
        let _ = animator.on_pointer_motion(
            &cfg,
            &layout,
            r0.x as f64 + r0.width as f64 * 0.5,
            r0.y as f64 + r0.height as f64 * 0.5,
        );
        for _ in 0..60 {
            animator.step(&cfg, &layout, 1.0 / 120.0);
        }
        assert_eq!(animator.z_order(), &[1, 0]);

        let w = layout.surface_width;
        let h = layout.surface_height;
        let mut buf = vec![0u8; (w * h * 4) as usize];
        render_dock_animated(
            &cfg,
            &layout,
            &animator,
            (0.0, 0.0),
            false,
            None,
            &mut cache,
            None,
            1.0,
            &mut buf,
            w,
            h,
        );

        // Inside the overlap zone at the right edge of redapp's magnified icon_rect (inside blueapp's x range),
        // redapp (#ff0000 -> BGRA [0, 0, 255, 255]) must win over blueapp!
        let r_red = animator.animated_items()[0].icon_rect;
        let sample_x = (r_red.x + r_red.w - 3.0).floor() as u32;
        let sample_y = (r_red.y + r_red.h * 0.5).floor() as u32;
        let idx = ((sample_y * w + sample_x) * 4) as usize;
        assert!(
            buf[idx + 2] > buf[idx],
            "expected redapp (R={}) to paint over blueapp (B={}) at overlap ({sample_x},{sample_y})",
            buf[idx + 2],
            buf[idx]
        );
    }

    #[test]
    fn render_dock_animated_skip_draw_hidden_clears_buffer() {
        let tmp = TempDir::new("skip_draw_hidden");
        let mut cache = test_icon_cache(&tmp);
        let cfg = DockConfig::default();
        let items = vec![DisplayItem::Launcher];
        let layout = DockLayout::compute(&cfg, items, None);
        let mut animator = SnappyAnimator::with_capacity(1);
        animator.sync_layout(&cfg, &layout);

        let w = layout.surface_width;
        let h = layout.surface_height;
        let mut buf = vec![0xAAu8; (w * h * 4) as usize];
        render_dock_animated(
            &cfg,
            &layout,
            &animator,
            (0.0, 0.0),
            true,
            None,
            &mut cache,
            None,
            1.0,
            &mut buf,
            w,
            h,
        );
        assert!(buf.iter().all(|&b| b == 0));
    }

    #[test]
    fn custom_launcher_glyph_renders_without_dots() {
        let tmp = TempDir::new("custom_glyph");
        let mut cache = test_icon_cache(&tmp);
        let mut te = TextEngine::new();
        assert!(uses_default_launcher_dots("dots"));
        assert!(uses_default_launcher_dots(""));
        assert!(!uses_default_launcher_dots("A"));

        let mut dots_cfg = DockConfig::default();
        dots_cfg.theme.bg = Color::TRANSPARENT;
        dots_cfg.theme.border_width = 0;

        let mut glyph_cfg = dots_cfg.clone();
        glyph_cfg.launcher_icon = "A".to_string();

        let items = vec![DisplayItem::Launcher];
        let layout = DockLayout::compute(&glyph_cfg, items, None);
        let mut anim = SnappyAnimator::with_capacity(1);
        anim.sync_layout(&glyph_cfg, &layout);

        let w = layout.surface_width;
        let h = layout.surface_height;
        let mut dots_buf = vec![0u8; (w * h * 4) as usize];
        let mut glyph_buf = vec![0u8; (w * h * 4) as usize];

        render_dock_animated(
            &dots_cfg,
            &layout,
            &anim,
            (0.0, 0.0),
            false,
            None,
            &mut cache,
            Some(&mut te),
            1.0,
            &mut dots_buf,
            w,
            h,
        );
        render_dock_animated(
            &glyph_cfg,
            &layout,
            &anim,
            (0.0, 0.0),
            false,
            None,
            &mut cache,
            Some(&mut te),
            1.0,
            &mut glyph_buf,
            w,
            h,
        );

        assert!(glyph_buf.iter().any(|&b| b != 0));
        assert_ne!(dots_buf, glyph_buf);
    }

    #[test]
    fn render_dock_animated_slide_offsets_clip_cleanly_all_edges() {
        use snappy_core::config::{AutoHideMode, Margins, Position};

        let tmp = TempDir::new("slide_offsets");
        let mut cache = test_icon_cache(&tmp);

        for pos in [Position::Bottom, Position::Top, Position::Left, Position::Right] {
            let cfg = DockConfig {
                mode: DockMode::Snappy,
                autohide_mode: AutoHideMode::Always,
                position: pos,
                margins: Margins {
                    top: 6,
                    bottom: 6,
                    left: 6,
                    right: 6,
                },
                ..DockConfig::default()
            };
            let items = vec![
                DisplayItem::Launcher,
                DisplayItem::App(make_app("kitty", true, 1)),
            ];
            let layout = DockLayout::compute(&cfg, items, None);
            let mut animator = SnappyAnimator::with_capacity(layout.items.len());
            animator.sync_layout(&cfg, &layout);

            let half_travel = (layout.cross_axis_thickness as i32 + layout.edge_padding) as f32 * 0.5;
            let slide = match pos {
                Position::Bottom => (0.0, half_travel),
                Position::Top => (0.0, -half_travel),
                Position::Left => (-half_travel, 0.0),
                Position::Right => (half_travel, 0.0),
            };
            let w = layout.surface_width;
            let h = layout.surface_height;
            let mut buf = vec![0u8; (w * h * 4) as usize];
            render_dock_animated(
                &cfg,
                &layout,
                &animator,
                slide,
                false,
                None,
                &mut cache,
                None,
                1.0,
                &mut buf,
                w,
                h,
            );
            assert!(
                buf.iter().any(|&b| b != 0),
                "expected partial slide for {pos:?} to leave visible pixels"
            );
        }
    }
}
