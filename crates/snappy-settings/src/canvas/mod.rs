//! Shared GSK GPU drawing primitives, Pango text rendering, and icon helpers.

pub mod pinned_shelf;
pub mod placement;
pub mod snappy_lab;
pub mod theme_preview;

use gtk4::prelude::*;
use gtk4::{gdk, graphene, gsk, pango};

use crate::icons::PreviewIconItem;
use crate::model::friendly_app_label;
use crate::theme::{Palette, rgba_with_alpha};

/// Builds a `gsk::RoundedRect` with uniform corner radius clamped safely to box dimensions.
pub fn rounded_rect(bounds: &graphene::Rect, radius: f32) -> gsk::RoundedRect {
    let max_r = (bounds.width().min(bounds.height()) * 0.5).max(0.0);
    gsk::RoundedRect::from_rect(*bounds, radius.clamp(0.0, max_r))
}

/// Fills a rounded rectangle via native GSK GPU node.
pub fn fill_rounded_rect(
    snapshot: &gtk4::Snapshot,
    bounds: &graphene::Rect,
    radius: f32,
    color: &gdk::RGBA,
) {
    if color.alpha() <= 0.001 || bounds.width() <= 0.0 || bounds.height() <= 0.0 {
        return;
    }
    let rr = rounded_rect(bounds, radius);
    snapshot.push_rounded_clip(&rr);
    snapshot.append_color(color, bounds);
    snapshot.pop();
}

/// Strokes a rounded rectangle cleanly using GTK's border node when aligned, or a GSK path.
pub fn stroke_rounded_rect(
    snapshot: &gtk4::Snapshot,
    bounds: &graphene::Rect,
    radius: f32,
    width: f32,
    color: &gdk::RGBA,
) {
    if width <= 0.0 || color.alpha() <= 0.001 || bounds.width() <= 0.0 || bounds.height() <= 0.0 {
        return;
    }
    let half = width * 0.5;
    let inset = graphene::Rect::new(
        bounds.x() + half,
        bounds.y() + half,
        (bounds.width() - width).max(0.0),
        (bounds.height() - width).max(0.0),
    );
    if inset.width() <= 0.0 || inset.height() <= 0.0 {
        return;
    }
    let builder = gsk::PathBuilder::new();
    builder.add_rounded_rect(&rounded_rect(&inset, (radius - half).max(0.0)));
    let path = builder.to_path();
    let stroke = gsk::Stroke::new(width);
    snapshot.append_stroke(&path, &stroke, color);
}

/// Fills a circle via GSK path node.
pub fn fill_circle(snapshot: &gtk4::Snapshot, cx: f32, cy: f32, radius: f32, color: &gdk::RGBA) {
    if radius <= 0.0 || color.alpha() <= 0.001 {
        return;
    }
    let builder = gsk::PathBuilder::new();
    builder.add_circle(&graphene::Point::new(cx, cy), radius);
    snapshot.append_fill(&builder.to_path(), gsk::FillRule::Winding, color);
}

/// Strokes a straight line segment (optionally dashed).
#[allow(clippy::too_many_arguments)]
pub fn stroke_line(
    snapshot: &gtk4::Snapshot,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    width: f32,
    color: &gdk::RGBA,
    dash: Option<&[f32]>,
) {
    if width <= 0.0 || color.alpha() <= 0.001 {
        return;
    }
    let builder = gsk::PathBuilder::new();
    builder.move_to(x1, y1);
    builder.line_to(x2, y2);
    let stroke = gsk::Stroke::new(width);
    if let Some(pattern) = dash {
        stroke.set_dash(pattern);
    }
    snapshot.append_stroke(&builder.to_path(), &stroke, color);
}

/// Draws a dot-grid pattern in a single GPU repeat pass (`snapshot.push_repeat`).
pub fn draw_dot_grid(
    snapshot: &gtk4::Snapshot,
    bounds: &graphene::Rect,
    spacing: f32,
    dot_radius: f32,
    color: &gdk::RGBA,
) {
    if spacing <= 2.0 || bounds.width() <= 0.0 || bounds.height() <= 0.0 || color.alpha() <= 0.001 {
        return;
    }
    let tile = graphene::Rect::new(bounds.x(), bounds.y(), spacing, spacing);
    snapshot.push_repeat(bounds, Some(&tile));
    fill_circle(
        snapshot,
        bounds.x() + spacing * 0.5,
        bounds.y() + spacing * 0.5,
        dot_radius,
        color,
    );
    snapshot.pop();
}

/// Text alignment modes matching pixel-snapped Pango layout placement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlign {
    Start,
    Center,
    End,
}

/// Draws hardware-cached Pango text positioned by `(anchor_x, anchor_y)`.
#[allow(clippy::too_many_arguments)]
pub fn draw_pango_text(
    widget: &gtk4::Widget,
    snapshot: &gtk4::Snapshot,
    content: &str,
    anchor_x: f32,
    anchor_y: f32,
    size_px: f32,
    weight: pango::Weight,
    monospace: bool,
    h_align: TextAlign,
    v_align: TextAlign,
    color: &gdk::RGBA,
) {
    if content.is_empty() || color.alpha() <= 0.001 {
        return;
    }
    let layout = widget.create_pango_layout(Some(content));
    let mut font_desc = pango::FontDescription::new();
    font_desc.set_family(if monospace { "monospace" } else { "sans" });
    font_desc.set_weight(weight);
    font_desc.set_absolute_size(f64::from(size_px) * f64::from(pango::SCALE));
    layout.set_font_description(Some(&font_desc));

    let (_ink, logical) = layout.pixel_extents();
    let w = logical.width() as f32;
    let h = logical.height() as f32;

    let draw_x = match h_align {
        TextAlign::Start => anchor_x,
        TextAlign::Center => anchor_x - w * 0.5,
        TextAlign::End => anchor_x - w,
    };
    let draw_y = match v_align {
        TextAlign::Start => anchor_y,
        TextAlign::Center => anchor_y - h * 0.5,
        TextAlign::End => anchor_y - h,
    };

    snapshot.save();
    snapshot.translate(&graphene::Point::new(draw_x, draw_y));
    snapshot.append_layout(&layout, color);
    snapshot.restore();
}

/// Renders a resolved GPU icon texture (with Trilinear mip-filtering) or a colored monogram badge.
pub fn draw_icon_or_monogram(
    widget: &gtk4::Widget,
    snapshot: &gtk4::Snapshot,
    rect: &graphene::Rect,
    item: &PreviewIconItem,
    p: Palette,
    opacity: f32,
) {
    let op = opacity.clamp(0.0, 1.0);
    if op <= 0.0 || rect.width() <= 0.0 || rect.height() <= 0.0 {
        return;
    }

    if let Some(ref tex) = item.texture {
        if op < 0.999 {
            snapshot.push_opacity(f64::from(op));
        }
        snapshot.append_scaled_texture(tex, gsk::ScalingFilter::Trilinear, rect);
        if op < 0.999 {
            snapshot.pop();
        }
        return;
    }

    let badge_bg = monogram_color(&item.class_name, p, op);
    let min_dim = rect.width().min(rect.height());
    let radius = (min_dim * 0.26).clamp(3.0, 12.0);
    fill_rounded_rect(snapshot, rect, radius, &badge_bg);
    stroke_rounded_rect(
        snapshot,
        rect,
        radius,
        1.0,
        &gdk::RGBA::new(1.0, 1.0, 1.0, 0.24 * op),
    );

    let initial = monogram_initial(item);
    let mut buf = [0u8; 4];
    let text_str = initial.encode_utf8(&mut buf);
    let font_size = (min_dim * 0.50).max(9.0);
    let text_col = gdk::RGBA::new(1.0, 1.0, 1.0, 0.96 * op);
    draw_pango_text(
        widget,
        snapshot,
        text_str,
        rect.x() + rect.width() * 0.5,
        rect.y() + rect.height() * 0.5,
        font_size,
        pango::Weight::Bold,
        false,
        TextAlign::Center,
        TextAlign::Center,
        &text_col,
    );
}

/// Fallback preview items shown when no desktop/pinned icons have been resolved yet.
pub fn fallback_preview_items(count: usize) -> Vec<PreviewIconItem> {
    const SAMPLES: &[(&str, &str)] = &[
        ("firefox", "Firefox"),
        ("kitty", "Kitty"),
        ("org.gnome.Nautilus", "Nautilus"),
        ("code", "Code"),
        ("spotify", "Spotify"),
        ("discord", "Discord"),
        ("obsidian", "Obsidian"),
        ("gimp", "GIMP"),
        ("vlc", "VLC"),
    ];

    SAMPLES
        .iter()
        .take(count.min(SAMPLES.len()))
        .map(|(class_name, label)| PreviewIconItem {
            class_name: (*class_name).to_string(),
            label: (*label).to_string(),
            texture: None,
        })
        .collect()
}

fn monogram_initial(item: &PreviewIconItem) -> char {
    let source = if item.label.trim().is_empty() {
        friendly_app_label(&item.class_name)
    } else {
        item.label.trim().to_string()
    };

    source
        .chars()
        .find(|ch| ch.is_alphanumeric())
        .and_then(|ch| ch.to_uppercase().next())
        .unwrap_or('A')
}

fn monogram_color(class_name: &str, p: Palette, opacity: f32) -> gdk::RGBA {
    let palette = [
        p.primary,
        gdk::RGBA::new(0.32, 0.58, 0.94, 1.0),
        gdk::RGBA::new(0.24, 0.70, 0.56, 1.0),
        gdk::RGBA::new(0.86, 0.45, 0.34, 1.0),
        gdk::RGBA::new(0.76, 0.48, 0.88, 1.0),
        gdk::RGBA::new(0.84, 0.62, 0.24, 1.0),
        gdk::RGBA::new(0.30, 0.68, 0.78, 1.0),
    ];

    let mut hash: u32 = 2_166_136_261;
    for b in class_name.trim().to_ascii_lowercase().bytes() {
        hash ^= u32::from(b);
        hash = hash.wrapping_mul(16_777_619);
    }

    let base = palette[(hash as usize) % palette.len()];
    rgba_with_alpha(
        gdk::RGBA::new(
            base.red() * 0.82,
            base.green() * 0.82,
            base.blue() * 0.82,
            1.0,
        ),
        base.alpha() * opacity,
    )
}
