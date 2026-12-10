//! Shared `tiny-skia` drawing primitives and RGBA -> BGRA buffer swizzling.

use snappy_core::color::Color;
use tiny_skia::{
    FillRule, GradientStop, LinearGradient, Paint, Path, PathBuilder, PixmapMut, Point,
    Rect as SkiaRect, SpreadMode, Stroke, Transform,
};

/// Standard cubic-Bezier circle approximation factor `4 * (sqrt(2) - 1) / 3`.
const KAPPA: f32 = 0.552_284_8;

/// Swizzles a premultiplied RGBA pixel buffer in-place to premultiplied BGRA
/// (`wl_shm::Format::Argb8888` on little-endian).
pub fn swizzle_rgba_to_bgra(buf: &mut [u8]) {
    for px in buf.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
}

pub(crate) fn solid_paint(color: Color) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(tiny_skia::Color::from_rgba8(
        color.r, color.g, color.b, color.a,
    ));
    paint.anti_alias = true;
    paint
}

pub(crate) fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, radius: f32) -> Option<Path> {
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
    pb.cubic_to(
        right,
        bottom - r + c,
        right - r + c,
        bottom,
        right - r,
        bottom,
    );
    pb.line_to(x + r, bottom);
    pb.cubic_to(x + r - c, bottom, x, bottom - r + c, x, bottom - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - c, x + r - c, y, x + r, y);
    pb.close();
    pb.finish()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_inset_border(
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
pub(crate) fn draw_fade_separator(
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
    let paint = Paint {
        shader,
        anti_alias: true,
        ..Default::default()
    };
    let path = PathBuilder::from_rect(rect);
    pixmap.fill_path(
        &path,
        &paint,
        FillRule::Winding,
        Transform::identity(),
        None,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swizzle_rgba_to_bgra_swaps_r_and_b_in_place() {
        let mut buf = [10, 20, 30, 40, 255, 128, 0, 200];
        swizzle_rgba_to_bgra(&mut buf);
        assert_eq!(buf, [30, 20, 10, 40, 0, 128, 255, 200]);
    }
}
