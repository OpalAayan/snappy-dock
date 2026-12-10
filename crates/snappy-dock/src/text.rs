//! Pure-Rust text shaping and glyph rasterization engine (`cosmic-text` -> `tiny-skia`).

use std::borrow::Cow;
use std::fmt;

use cosmic_text::{
    Attrs, Buffer, Family, FontSystem, Metrics, Shaping, SwashCache, SwashContent, Weight, Wrap,
};
use snappy_core::color::Color;
use snappy_core::config::FontWeight;
use tiny_skia::PixmapMut;

const LINE_HEIGHT_FACTOR: f32 = 1.35;
/// Periodically reset `SwashCache` after this many draw/measure operations so
/// rasterized glyph memory stays bounded over weeks of 24/7 uptime.
const SWASH_CACHE_RESET_INTERVAL: u64 = 4096;

/// Style parameters for single-line text rendering.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextStyle<'a> {
    pub family: &'a str,
    pub weight: FontWeight,
    pub font_size: f32,
    pub color: Color,
}

/// Reusable `cosmic-text` font discovery, shaping, and glyph rasterization engine.
///
/// Create once and reuse across frames to avoid repeated system font enumeration
/// and glyph rasterization.
pub struct TextEngine {
    font_system: FontSystem,
    swash_cache: SwashCache,
    op_count: u64,
    cache_resets: u64,
}

impl fmt::Debug for TextEngine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TextEngine").finish_non_exhaustive()
    }
}

impl Default for TextEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl TextEngine {
    /// Initializes a new [`TextEngine`] with system font discovery.
    pub fn new() -> Self {
        Self {
            font_system: FontSystem::new(),
            swash_cache: SwashCache::new(),
            op_count: 0,
            cache_resets: 0,
        }
    }

    /// Returns the number of times the internal `SwashCache` has been recycled.
    pub fn cache_resets(&self) -> u64 {
        self.cache_resets
    }

    fn record_glyph_op(&mut self) {
        self.op_count += 1;
        if self.op_count >= SWASH_CACHE_RESET_INTERVAL {
            self.swash_cache = SwashCache::new();
            self.op_count = 0;
            self.cache_resets = self.cache_resets.saturating_add(1);
        }
    }

    /// Measures a single line of text in logical pixels `(width, height)`.
    ///
    /// Width and height are clamped non-negative, with a height floor of
    /// `(font_size * 1.35).max(1.0)` even for empty strings.
    pub fn measure_line(
        &mut self,
        text: &str,
        family: &str,
        weight: FontWeight,
        font_size: f32,
    ) -> (f32, f32) {
        let fs = sanitize_font_size(font_size);
        let line_h = (fs * LINE_HEIGHT_FACTOR).max(1.0);
        if text.is_empty() {
            return (0.0, line_h);
        }

        let buffer = self.shape_single_line(text, family, weight, fs, line_h);
        let mut max_w: f32 = 0.0;
        let mut max_h: f32 = line_h;
        for run in buffer.layout_runs() {
            max_w = max_w.max(run.line_w);
            max_h = max_h.max(run.line_height);
        }
        self.record_glyph_op();
        (max_w.max(0.0), max_h.max(line_h))
    }

    /// Truncates `text` at UTF-8 character boundaries and appends `"…"` if its
    /// measured logical width exceeds `max_width`.
    pub fn ellipsize_line(
        &mut self,
        text: &str,
        family: &str,
        weight: FontWeight,
        font_size: f32,
        max_width: f32,
    ) -> String {
        if text.is_empty() || !max_width.is_finite() || max_width <= 0.0 {
            return String::new();
        }

        let (full_w, _) = self.measure_line(text, family, weight, font_size);
        if full_w <= max_width {
            return text.to_string();
        }

        let mut boundaries: Vec<usize> = text.char_indices().map(|(idx, _)| idx).collect();
        boundaries.push(text.len());

        let mut candidate = String::with_capacity(text.len() + '…'.len_utf8());
        let mut best: Option<usize> = None;
        let mut lo = 0usize;
        let mut hi = boundaries.len().saturating_sub(2);

        while lo <= hi {
            let mid = lo + (hi - lo) / 2;
            let end_byte = boundaries[mid];
            candidate.clear();
            candidate.push_str(&text[..end_byte]);
            candidate.push('…');

            let (w, _) = self.measure_line(&candidate, family, weight, font_size);
            if w <= max_width {
                best = Some(end_byte);
                lo = mid + 1;
            } else {
                if mid == 0 {
                    break;
                }
                hi = mid - 1;
            }
        }

        match best {
            Some(end_byte) => {
                let mut out = String::with_capacity(end_byte + '…'.len_utf8());
                out.push_str(&text[..end_byte]);
                out.push('…');
                out
            }
            None => String::new(),
        }
    }

    /// Shapes, optionally ellipsizes, and rasterizes a single line of text into a
    /// premultiplied RGBA `tiny_skia::PixmapMut` using Porter-Duff `SrcOver`.
    ///
    /// Coordinates and `max_width_logical` / `box_height_logical` are in logical pixels;
    /// `scale` is the output buffer scale factor. Returns the logical `(width, height)`
    /// of the drawn text.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_text(
        &mut self,
        pixmap: &mut PixmapMut<'_>,
        text: &str,
        style: TextStyle<'_>,
        x_logical: f32,
        y_logical: f32,
        max_width_logical: Option<f32>,
        align_center_x: bool,
        box_height_logical: f32,
        scale: f32,
    ) -> (f32, f32) {
        let safe_scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        let font_size_logical = sanitize_font_size(style.font_size);
        let line_h_logical = (font_size_logical * LINE_HEIGHT_FACTOR).max(1.0);

        if text.is_empty() || !x_logical.is_finite() || !y_logical.is_finite() || style.color.a == 0
        {
            return (0.0, line_h_logical);
        }

        let drawn_text: Cow<'_, str> = match max_width_logical {
            Some(mw) => Cow::Owned(self.ellipsize_line(
                text,
                style.family,
                style.weight,
                font_size_logical,
                mw,
            )),
            None => Cow::Borrowed(text),
        };

        if drawn_text.is_empty() {
            return (0.0, line_h_logical);
        }

        let font_size_px = (font_size_logical * safe_scale).max(1.0);
        let line_height_px = (font_size_logical * LINE_HEIGHT_FACTOR * safe_scale).max(1.0);
        let buffer = self.shape_single_line(
            &drawn_text,
            style.family,
            style.weight,
            font_size_px,
            line_height_px,
        );

        let dst_w = pixmap.width() as i32;
        let dst_h = pixmap.height() as i32;
        let dst_bytes = pixmap.data_mut();
        if dst_w <= 0 || dst_h <= 0 || dst_bytes.is_empty() {
            return (0.0, line_h_logical);
        }

        let mut drawn_w_px = 0.0_f32;
        let mut drawn_h_px = line_height_px;

        for run in buffer.layout_runs() {
            drawn_w_px = drawn_w_px.max(run.line_w);
            drawn_h_px = drawn_h_px.max(run.line_height);

            let x_start_px = if align_center_x {
                match max_width_logical {
                    Some(mw) if mw.is_finite() => {
                        let box_w_px = (mw.max(0.0)) * safe_scale;
                        x_logical * safe_scale + (box_w_px - run.line_w) * 0.5
                    }
                    _ => x_logical * safe_scale,
                }
            } else {
                x_logical * safe_scale
            };

            let y_start_px = if box_height_logical.is_finite() && box_height_logical > 0.0 {
                let box_h_px = box_height_logical * safe_scale;
                y_logical * safe_scale + (box_h_px - run.line_height) * 0.5
            } else {
                y_logical * safe_scale
            };

            for glyph in run.glyphs {
                let physical = glyph.physical((x_start_px, y_start_px + run.line_y), 1.0);
                let Some(image) = self
                    .swash_cache
                    .get_image(&mut self.font_system, physical.cache_key)
                    .as_ref()
                else {
                    continue;
                };

                let gw = image.placement.width as i32;
                let gh = image.placement.height as i32;
                if gw <= 0 || gh <= 0 {
                    continue;
                }

                let origin_x = physical.x + image.placement.left;
                let origin_y = physical.y - image.placement.top;

                composite_glyph(
                    dst_bytes,
                    dst_w,
                    dst_h,
                    origin_x,
                    origin_y,
                    gw,
                    gh,
                    image.content,
                    &image.data,
                    style.color,
                );
            }
        }

        self.record_glyph_op();

        (
            (drawn_w_px / safe_scale).max(0.0),
            (drawn_h_px / safe_scale).max(line_h_logical),
        )
    }

    fn shape_single_line(
        &mut self,
        text: &str,
        family: &str,
        weight: FontWeight,
        font_size: f32,
        line_height: f32,
    ) -> Buffer {
        let metrics = Metrics::new(font_size, line_height);
        let mut buffer = Buffer::new(&mut self.font_system, metrics);
        let attrs = Attrs::new()
            .family(map_family(family))
            .weight(map_font_weight(weight));
        let mut borrowed = buffer.borrow_with(&mut self.font_system);
        borrowed.set_wrap(Wrap::None);
        borrowed.set_size(None, None);
        borrowed.set_text(text, &attrs, Shaping::Advanced, None);
        borrowed.shape_until_scroll(false);
        buffer
    }
}

/// Maps Snappy Dock's [`FontWeight`] to `cosmic_text::Weight`.
pub const fn map_font_weight(w: FontWeight) -> Weight {
    match w {
        FontWeight::Light => Weight(300),
        FontWeight::Normal => Weight(400),
        FontWeight::Medium => Weight(500),
        FontWeight::SemiBold => Weight(600),
        FontWeight::Bold => Weight(700),
    }
}

/// Maps a configured font family string to `cosmic_text::Family`.
pub fn map_family(family: &str) -> Family<'_> {
    let trimmed = family.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("sans")
        || trimmed.eq_ignore_ascii_case("sans-serif")
    {
        Family::SansSerif
    } else if trimmed.eq_ignore_ascii_case("monospace") || trimmed.eq_ignore_ascii_case("mono") {
        Family::Monospace
    } else if trimmed.eq_ignore_ascii_case("serif") {
        Family::Serif
    } else {
        Family::Name(trimmed)
    }
}

fn sanitize_font_size(font_size: f32) -> f32 {
    if font_size.is_finite() {
        font_size.max(1.0)
    } else {
        12.0
    }
}

#[allow(clippy::too_many_arguments)]
fn composite_glyph(
    dst: &mut [u8],
    dst_w: i32,
    dst_h: i32,
    origin_x: i32,
    origin_y: i32,
    gw: i32,
    gh: i32,
    content: SwashContent,
    src_data: &[u8],
    color: Color,
) {
    let y_start = (-origin_y).max(0);
    let y_end = (dst_h - origin_y).min(gh);
    let x_start = (-origin_x).max(0);
    let x_end = (dst_w - origin_x).min(gw);
    if x_start >= x_end || y_start >= y_end {
        return;
    }

    for gy in y_start..y_end {
        let py = (origin_y + gy) as usize;
        for gx in x_start..x_end {
            let px = (origin_x + gx) as usize;
            let src_pixel_idx = (gy as usize) * (gw as usize) + (gx as usize);
            let [sr, sg, sb, sa] = match content {
                SwashContent::Mask => {
                    let Some(&cov) = src_data.get(src_pixel_idx) else {
                        continue;
                    };
                    if cov == 0 {
                        continue;
                    }
                    let sa = mul_div_255(color.a, cov);
                    if sa == 0 {
                        continue;
                    }
                    [
                        mul_div_255(color.r, sa),
                        mul_div_255(color.g, sa),
                        mul_div_255(color.b, sa),
                        sa,
                    ]
                }
                SwashContent::Color => {
                    let base = src_pixel_idx * 4;
                    let Some(slice) = src_data.get(base..base + 4) else {
                        continue;
                    };
                    let [r, g, b, a] = [slice[0], slice[1], slice[2], slice[3]];
                    if a == 0 {
                        continue;
                    }
                    if color.a == 255 {
                        [r, g, b, a]
                    } else {
                        [
                            mul_div_255(r, color.a),
                            mul_div_255(g, color.a),
                            mul_div_255(b, color.a),
                            mul_div_255(a, color.a),
                        ]
                    }
                }
                SwashContent::SubpixelMask => {
                    let base = src_pixel_idx * 4;
                    let Some(slice) = src_data.get(base..base + 4) else {
                        continue;
                    };
                    let cov = ((slice[0] as u16 + slice[1] as u16 + slice[2] as u16 + 1) / 3) as u8;
                    if cov == 0 {
                        continue;
                    }
                    let sa = mul_div_255(color.a, cov);
                    if sa == 0 {
                        continue;
                    }
                    [
                        mul_div_255(color.r, sa),
                        mul_div_255(color.g, sa),
                        mul_div_255(color.b, sa),
                        sa,
                    ]
                }
            };

            let dst_idx = (py * (dst_w as usize) + px) * 4;
            let Some(dst_px) = dst.get_mut(dst_idx..dst_idx + 4) else {
                continue;
            };
            if sa == 255 {
                dst_px.copy_from_slice(&[sr, sg, sb, 255]);
            } else {
                let inv_a = 255 - sa;
                dst_px[0] = sr.saturating_add(mul_div_255(dst_px[0], inv_a));
                dst_px[1] = sg.saturating_add(mul_div_255(dst_px[1], inv_a));
                dst_px[2] = sb.saturating_add(mul_div_255(dst_px[2], inv_a));
                dst_px[3] = sa.saturating_add(mul_div_255(dst_px[3], inv_a));
            }
        }
    }
}

#[inline]
const fn mul_div_255(a: u8, b: u8) -> u8 {
    ((a as u16 * b as u16 + 127) / 255) as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiny_skia::Pixmap;

    #[test]
    fn text_engine_is_send_for_background_warmup() {
        fn assert_send<T: Send>() {}
        assert_send::<TextEngine>();
    }

    #[test]
    fn family_and_weight_mapping() {
        assert_eq!(map_font_weight(FontWeight::Light), Weight(300));
        assert_eq!(map_font_weight(FontWeight::Normal), Weight(400));
        assert_eq!(map_font_weight(FontWeight::Medium), Weight(500));
        assert_eq!(map_font_weight(FontWeight::SemiBold), Weight(600));
        assert_eq!(map_font_weight(FontWeight::Bold), Weight(700));

        assert_eq!(map_family(""), Family::SansSerif);
        assert_eq!(map_family("  Sans "), Family::SansSerif);
        assert_eq!(map_family("sans-serif"), Family::SansSerif);
        assert_eq!(map_family("MONO"), Family::Monospace);
        assert_eq!(map_family("monospace"), Family::Monospace);
        assert_eq!(map_family("serif"), Family::Serif);
        assert_eq!(
            map_family("  JetBrainsMono Nerd Font "),
            Family::Name("JetBrainsMono Nerd Font")
        );
    }

    #[test]
    fn measure_ascii_chevrons_nerd_and_empty() {
        let mut engine = TextEngine::new();

        let (ew, eh) = engine.measure_line("", "Sans", FontWeight::Normal, 12.0);
        assert_eq!(ew, 0.0);
        assert!((eh - 16.2).abs() < 0.01);

        let (aw, ah) = engine.measure_line("Workspace 1", "Sans", FontWeight::Normal, 13.0);
        assert!(aw > 20.0);
        assert!(ah >= 13.0 * 1.35 - 0.01);

        let (cw, _) = engine.measure_line("‹ ›", "Sans", FontWeight::Normal, 16.0);
        assert!(cw > 0.0);

        let (nw, nh) = engine.measure_line("\u{f17c} Linux", "Sans", FontWeight::Bold, 14.0);
        assert!(nw > 0.0);
        assert!(nh >= 14.0 * 1.35 - 0.01);
    }

    #[test]
    fn ellipsize_utf8_multibyte_respects_max_width_and_boundaries() {
        let mut engine = TextEngine::new();
        let text = "日本語のタイトル — Snappy Dock 🚀";
        let (full_w, _) = engine.measure_line(text, "Sans", FontWeight::Normal, 13.0);

        let unchanged =
            engine.ellipsize_line(text, "Sans", FontWeight::Normal, 13.0, full_w + 10.0);
        assert_eq!(unchanged, text);

        let target_w = full_w * 0.5;
        let truncated = engine.ellipsize_line(text, "Sans", FontWeight::Normal, 13.0, target_w);
        assert!(truncated.ends_with('…'));
        assert!(truncated.len() < text.len());
        let (trunc_w, _) = engine.measure_line(&truncated, "Sans", FontWeight::Normal, 13.0);
        assert!(
            trunc_w <= target_w + 0.01,
            "truncated width {trunc_w} exceeded {target_w}"
        );

        let zero = engine.ellipsize_line(text, "Sans", FontWeight::Normal, 13.0, 0.0);
        assert!(zero.is_empty());
    }

    #[test]
    fn draw_text_renders_non_empty_pixels_at_1x_and_1_2x() {
        let mut engine = TextEngine::new();
        let style = TextStyle {
            family: "Sans",
            weight: FontWeight::Bold,
            font_size: 13.0,
            color: Color::from_rgba(205, 214, 244, 255),
        };

        for scale in [1.0_f32, 1.2_f32] {
            let w_px = (200.0 * scale).round() as u32;
            let h_px = (32.0 * scale).round() as u32;
            let mut pixmap = Pixmap::new(w_px, h_px).unwrap();
            let mut pm = pixmap.as_mut();

            let (drawn_w, drawn_h) = engine.draw_text(
                &mut pm,
                "Applications",
                style,
                8.0,
                0.0,
                Some(184.0),
                true,
                32.0,
                scale,
            );
            assert!(drawn_w > 10.0);
            assert!(drawn_h >= 13.0 * 1.35 - 0.1);

            let non_transparent = pixmap
                .data()
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|px| px[3] > 0)
                .count();
            assert!(
                non_transparent > 20,
                "expected rasterized text pixels at scale {scale}"
            );
        }
    }

    #[test]
    fn draw_text_clips_safely_on_out_of_bounds_coordinates() {
        let mut engine = TextEngine::new();
        let style = TextStyle {
            family: "Sans",
            weight: FontWeight::Normal,
            font_size: 14.0,
            color: Color::from_rgba(255, 255, 255, 220),
        };
        let mut pixmap = Pixmap::new(40, 20).unwrap();
        let mut pm = pixmap.as_mut();

        // Negative / overflowing coordinates must clip cleanly without panicking.
        let _ = engine.draw_text(
            &mut pm,
            "Very Long Clipping Test",
            style,
            -25.0,
            -12.0,
            None,
            false,
            20.0,
            1.0,
        );
        let _ = engine.draw_text(
            &mut pm,
            "Off Right Edge",
            style,
            30.0,
            12.0,
            None,
            false,
            20.0,
            1.5,
        );
        let _ = engine.draw_text(
            &mut pm, "Far Away", style, 5000.0, 5000.0, None, false, 20.0, 1.0,
        );
    }

    #[test]
    fn swash_cache_resets_after_operation_bound_and_keeps_rendering() {
        let mut engine = TextEngine::new();
        let style = TextStyle {
            family: "Sans",
            weight: FontWeight::Normal,
            font_size: 12.0,
            color: Color::from_rgba(255, 255, 255, 255),
        };
        let mut pixmap = Pixmap::new(120, 24).unwrap();
        let mut pm = pixmap.as_mut();

        assert_eq!(engine.cache_resets(), 0);
        for _ in 0..(SWASH_CACHE_RESET_INTERVAL - 1) {
            let _ = engine.measure_line("A", "Sans", FontWeight::Normal, 12.0);
        }
        assert_eq!(engine.cache_resets(), 0);

        let (w, _) = engine.draw_text(&mut pm, "Ready", style, 4.0, 0.0, None, false, 24.0, 1.0);
        assert!(w > 5.0);
        assert_eq!(engine.cache_resets(), 1);
        assert_eq!(engine.op_count, 0);

        // Rendering again after cache reset produces visible glyphs cleanly.
        pixmap.data_mut().fill(0);
        let mut pm2 = pixmap.as_mut();
        let (w2, _) = engine.draw_text(&mut pm2, "Ready", style, 4.0, 0.0, None, false, 24.0, 1.0);
        assert!(w2 > 5.0);
        assert!(pixmap.data().as_chunks::<4>().0.iter().any(|px| px[3] > 0));
    }
}
