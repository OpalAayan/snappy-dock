//! Color types, CSS/INI color parsing, and premultiplied RGBA/BGRA conversion.

use std::fmt;

/// Straight (non-premultiplied) 8-bit RGBA color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

/// Error returned when parsing a color string fails.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColorParseError {
    input: String,
    reason: &'static str,
}

impl ColorParseError {
    fn new(input: &str, reason: &'static str) -> Self {
        Self {
            input: input.to_string(),
            reason,
        }
    }
}

impl fmt::Display for ColorParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid color {:?}: {}", self.input, self.reason)
    }
}

impl std::error::Error for ColorParseError {}

impl Color {
    /// Fully transparent black (`#00000000`).
    pub const TRANSPARENT: Self = Self {
        r: 0,
        g: 0,
        b: 0,
        a: 0,
    };

    /// Creates an opaque color from RGB components.
    pub const fn from_rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    /// Creates a color from straight RGBA components.
    pub const fn from_rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// Creates a color from normalized floating-point RGBA channels (`0.0..=1.0`).
    ///
    /// Non-finite values are treated as `0.0`, and values outside `0.0..=1.0` are clamped.
    pub fn from_rgba_f32(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self {
            r: f32_channel_to_u8(r),
            g: f32_channel_to_u8(g),
            b: f32_channel_to_u8(b),
            a: f32_channel_to_u8(a),
        }
    }

    /// Converts this color to premultiplied `[R, G, B, A]` (suitable for `tiny-skia`).
    pub const fn to_premultiplied_rgba(self) -> [u8; 4] {
        if self.a == 255 {
            return [self.r, self.g, self.b, 255];
        }
        if self.a == 0 {
            return [0, 0, 0, 0];
        }
        let pm_r = premultiply_channel(self.r, self.a);
        let pm_g = premultiply_channel(self.g, self.a);
        let pm_b = premultiply_channel(self.b, self.a);
        [pm_r, pm_g, pm_b, self.a]
    }

    /// Converts this color to premultiplied `[B, G, R, A]` (Wayland `wl_shm` `ARGB8888` on little-endian).
    ///
    /// Note: Wayland `WL_SHM_FORMAT_ARGB8888` stores bytes in `[B, G, R, A]` order on x86_64/aarch64
    /// little-endian hosts, whereas `tiny-skia` produces `[R, G, B, A]`.
    pub const fn to_premultiplied_bgra(self) -> [u8; 4] {
        let [pm_r, pm_g, pm_b, a] = self.to_premultiplied_rgba();
        [pm_b, pm_g, pm_r, a]
    }

    /// Parses `#RGB`, `#RGBA`, `#RRGGBB`, `#RRGGBBAA`, `rgb(...)`, `rgba(...)`, or `transparent`.
    pub fn parse(input: &str) -> Result<Self, ColorParseError> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err(ColorParseError::new(input, "empty color string"));
        }

        if trimmed.eq_ignore_ascii_case("transparent") {
            return Ok(Self::TRANSPARENT);
        }

        if let Some(hex) = trimmed.strip_prefix('#') {
            return parse_hex(input, hex);
        }

        let lower = trimmed.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("rgba") {
            let inner = extract_parens(input, rest)?;
            return parse_rgb_functional(input, inner, true);
        }
        if let Some(rest) = lower.strip_prefix("rgb") {
            let inner = extract_parens(input, rest)?;
            return parse_rgb_functional(input, inner, false);
        }

        Err(ColorParseError::new(
            input,
            "expected #hex, rgb(...), rgba(...), or transparent",
        ))
    }

    /// Parses a color string directly into premultiplied `[R, G, B, A]`.
    pub fn parse_premultiplied(input: &str) -> Result<[u8; 4], ColorParseError> {
        Ok(Self::parse(input)?.to_premultiplied_rgba())
    }

    /// Formats this color as uppercase `#RRGGBB` (when opaque) or `#RRGGBBAA`.
    pub fn to_hex_string(self) -> String {
        if self.a == 255 {
            format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
        } else {
            format!("#{:02X}{:02X}{:02X}{:02X}", self.r, self.g, self.b, self.a)
        }
    }
}

/// Rounded 8-bit premultiplication: `(c * a + 127) / 255`.
///
/// Guarantees `premultiply_channel(c, a) <= a` for all `c, a`, which `tiny-skia` requires.
const fn premultiply_channel(c: u8, a: u8) -> u8 {
    ((c as u16 * a as u16 + 127) / 255) as u8
}

fn f32_channel_to_u8(v: f32) -> u8 {
    if !v.is_finite() {
        return 0;
    }
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn extract_parens<'a>(raw_input: &str, rest: &'a str) -> Result<&'a str, ColorParseError> {
    let rest = rest.trim();
    let Some(without_open) = rest.strip_prefix('(') else {
        return Err(ColorParseError::new(raw_input, "expected '('"));
    };
    let Some(inner) = without_open.strip_suffix(')') else {
        return Err(ColorParseError::new(raw_input, "expected closing ')'"));
    };
    Ok(inner)
}

fn parse_hex(raw_input: &str, hex: &str) -> Result<Color, ColorParseError> {
    let bytes = hex.as_bytes();
    match bytes.len() {
        3 => {
            let r = hex_nibble(raw_input, bytes[0])? * 17;
            let g = hex_nibble(raw_input, bytes[1])? * 17;
            let b = hex_nibble(raw_input, bytes[2])? * 17;
            Ok(Color::from_rgb(r, g, b))
        }
        4 => {
            let r = hex_nibble(raw_input, bytes[0])? * 17;
            let g = hex_nibble(raw_input, bytes[1])? * 17;
            let b = hex_nibble(raw_input, bytes[2])? * 17;
            let a = hex_nibble(raw_input, bytes[3])? * 17;
            Ok(Color::from_rgba(r, g, b, a))
        }
        6 => {
            let r = hex_byte(raw_input, bytes[0], bytes[1])?;
            let g = hex_byte(raw_input, bytes[2], bytes[3])?;
            let b = hex_byte(raw_input, bytes[4], bytes[5])?;
            Ok(Color::from_rgb(r, g, b))
        }
        8 => {
            let r = hex_byte(raw_input, bytes[0], bytes[1])?;
            let g = hex_byte(raw_input, bytes[2], bytes[3])?;
            let b = hex_byte(raw_input, bytes[4], bytes[5])?;
            let a = hex_byte(raw_input, bytes[6], bytes[7])?;
            Ok(Color::from_rgba(r, g, b, a))
        }
        _ => Err(ColorParseError::new(
            raw_input,
            "hex color must have 3, 4, 6, or 8 digits",
        )),
    }
}

fn hex_nibble(raw_input: &str, b: u8) -> Result<u8, ColorParseError> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(ColorParseError::new(raw_input, "invalid hex digit")),
    }
}

fn hex_byte(raw_input: &str, hi: u8, lo: u8) -> Result<u8, ColorParseError> {
    let h = hex_nibble(raw_input, hi)?;
    let l = hex_nibble(raw_input, lo)?;
    Ok((h << 4) | l)
}

fn parse_rgb_functional(
    raw_input: &str,
    inner: &str,
    has_alpha: bool,
) -> Result<Color, ColorParseError> {
    let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
    let expected_len = if has_alpha { 4 } else { 3 };
    if parts.len() != expected_len {
        return Err(ColorParseError::new(
            raw_input,
            if has_alpha {
                "rgba() requires exactly 4 comma-separated arguments"
            } else {
                "rgb() requires exactly 3 comma-separated arguments"
            },
        ));
    }

    let r = parse_u8_channel(raw_input, parts[0])?;
    let g = parse_u8_channel(raw_input, parts[1])?;
    let b = parse_u8_channel(raw_input, parts[2])?;
    let a = if has_alpha {
        parse_alpha_channel(raw_input, parts[3])?
    } else {
        255
    };

    Ok(Color::from_rgba(r, g, b, a))
}

fn parse_u8_channel(raw_input: &str, token: &str) -> Result<u8, ColorParseError> {
    if token.is_empty() {
        return Err(ColorParseError::new(raw_input, "empty RGB channel"));
    }
    token
        .parse::<u8>()
        .map_err(|_| ColorParseError::new(raw_input, "RGB channel must be an integer in 0..=255"))
}

fn parse_alpha_channel(raw_input: &str, token: &str) -> Result<u8, ColorParseError> {
    if token.is_empty() {
        return Err(ColorParseError::new(raw_input, "empty alpha channel"));
    }

    if let Some(pct_str) = token.strip_suffix('%') {
        let pct = pct_str
            .trim()
            .parse::<f64>()
            .map_err(|_| ColorParseError::new(raw_input, "invalid alpha percentage"))?;
        if !pct.is_finite() || !(0.0..=100.0).contains(&pct) {
            return Err(ColorParseError::new(
                raw_input,
                "alpha percentage must be within 0%..=100%",
            ));
        }
        return Ok(((pct / 100.0) * 255.0).round() as u8);
    }

    let alpha = token
        .parse::<f64>()
        .map_err(|_| ColorParseError::new(raw_input, "invalid alpha value"))?;
    if !alpha.is_finite() || !(0.0..=1.0).contains(&alpha) {
        return Err(ColorParseError::new(
            raw_input,
            "alpha value must be within 0.0..=1.0",
        ));
    }
    Ok((alpha * 255.0).round() as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_transparent_variants() {
        assert_eq!(Color::parse("transparent").unwrap(), Color::TRANSPARENT);
        assert_eq!(Color::parse("  TRANSPARENT  ").unwrap(), Color::TRANSPARENT);
        assert_eq!(
            Color::parse_premultiplied("Transparent").unwrap(),
            [0, 0, 0, 0]
        );
    }

    #[test]
    fn parse_hex_formats() {
        assert_eq!(
            Color::parse("#abc").unwrap(),
            Color::from_rgb(0xaa, 0xbb, 0xcc)
        );
        assert_eq!(
            Color::parse("#abc8").unwrap(),
            Color::from_rgba(0xaa, 0xbb, 0xcc, 0x88)
        );
        assert_eq!(
            Color::parse("#1E1E2E").unwrap(),
            Color::from_rgb(0x1e, 0x1e, 0x2e)
        );
        assert_eq!(
            Color::parse(" #0000007D ").unwrap(),
            Color::from_rgba(0x00, 0x00, 0x00, 0x7d)
        );
        assert_eq!(
            Color::parse("#FFFFFF33").unwrap(),
            Color::from_rgba(0xff, 0xff, 0xff, 0x33)
        );
    }

    #[test]
    fn parse_rgb_and_rgba() {
        assert_eq!(
            Color::parse("rgb(10, 20, 30)").unwrap(),
            Color::from_rgb(10, 20, 30)
        );
        assert_eq!(
            Color::parse("RGBA( 255 , 128 , 0 , 0.5 )").unwrap(),
            Color::from_rgba(255, 128, 0, 128)
        );
        assert_eq!(
            Color::parse("rgba(255, 255, 255, 1.0)").unwrap(),
            Color::from_rgba(255, 255, 255, 255)
        );
        assert_eq!(
            Color::parse("rgba(100, 150, 200, 0)").unwrap(),
            Color::from_rgba(100, 150, 200, 0)
        );
        assert_eq!(
            Color::parse("rgba(200, 100, 50, 50%)").unwrap(),
            Color::from_rgba(200, 100, 50, 128)
        );
    }

    #[test]
    fn premultiply_and_bgra_swizzle() {
        let opaque = Color::from_rgba(200, 100, 50, 255);
        assert_eq!(opaque.to_premultiplied_rgba(), [200, 100, 50, 255]);
        assert_eq!(opaque.to_premultiplied_bgra(), [50, 100, 200, 255]);

        let zero_alpha = Color::from_rgba(200, 100, 50, 0);
        assert_eq!(zero_alpha.to_premultiplied_rgba(), [0, 0, 0, 0]);
        assert_eq!(zero_alpha.to_premultiplied_bgra(), [0, 0, 0, 0]);

        // 0x80 = 128: (255 * 128 + 127) / 255 = 128; (100 * 128 + 127) / 255 = 50
        let semi = Color::from_rgba(255, 100, 0, 128);
        assert_eq!(semi.to_premultiplied_rgba(), [128, 50, 0, 128]);
        assert_eq!(semi.to_premultiplied_bgra(), [0, 50, 128, 128]);
    }

    #[test]
    fn from_rgba_f32_clamps_and_handles_non_finite() {
        assert_eq!(
            Color::from_rgba_f32(1.5, -0.2, 0.5, f32::NAN),
            Color::from_rgba(255, 0, 128, 0)
        );
    }

    #[test]
    fn to_hex_string_formats_opaque_and_alpha() {
        assert_eq!(Color::from_rgb(0xcb, 0xa6, 0xf7).to_hex_string(), "#CBA6F7");
        assert_eq!(
            Color::from_rgba(0x1e, 0x1e, 0x2e, 0xcc).to_hex_string(),
            "#1E1E2ECC"
        );
        assert_eq!(Color::TRANSPARENT.to_hex_string(), "#00000000");
    }

    #[test]
    fn reject_invalid_colors() {
        for bad in [
            "",
            "   ",
            "#",
            "#12",
            "#12345",
            "#1234567",
            "#123456789",
            "#GGGGGG",
            "notacolor",
            "rgb(1, 2)",
            "rgb(1, 2, 3, 4)",
            "rgb(256, 0, 0)",
            "rgb(-1, 0, 0)",
            "rgba(0, 0, 0)",
            "rgba(0, 0, 0, 1.5)",
            "rgba(0, 0, 0, -0.1)",
            "rgba(0, 0, 0, 120%)",
            "rgba(0, 0, 0, 0.5, 1)",
            "rgba(0, 0, 0, 0.5",
            "rgba 0, 0, 0, 0.5)",
            "rgba(0, 0, 0, NaN)",
            "rgba(0, 0, 0, inf)",
            "rgba(0, 0, 0, inf%)",
        ] {
            assert!(Color::parse(bad).is_err(), "expected error for {bad:?}");
        }
    }

    #[test]
    fn premultiply_invariant_holds_for_all_alpha_values() {
        for a in 0..=255u8 {
            let pm = Color::from_rgba(255, 200, 1, a).to_premultiplied_rgba();
            assert!(pm[0] <= pm[3]);
            assert!(pm[1] <= pm[3]);
            assert!(pm[2] <= pm[3]);
            assert_eq!(pm[3], a);
        }
    }
}
