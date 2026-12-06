//! Material 3 Charcoal-Lavender Dark & Light semantic palette and GTK4 CSS stylesheet.

use gtk4::gdk;
use snappy_core::color::Color;

/// Semantic Material 3 + Libadwaita color palette shared between CSS and GPU canvases.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub bg: gdk::RGBA,
    pub sidebar_bg: gdk::RGBA,
    pub header_bg: gdk::RGBA,
    pub surface: gdk::RGBA,
    pub surface_high: gdk::RGBA,
    pub surface_highest: gdk::RGBA,
    pub primary: gdk::RGBA,
    pub on_primary: gdk::RGBA,
    pub primary_container: gdk::RGBA,
    pub on_primary_container: gdk::RGBA,
    pub secondary_container: gdk::RGBA,
    pub on_secondary_container: gdk::RGBA,
    pub outline: gdk::RGBA,
    pub outline_variant: gdk::RGBA,
    pub text: gdk::RGBA,
    pub text_secondary: gdk::RGBA,
    pub text_muted: gdk::RGBA,
    pub warning: gdk::RGBA,
    pub warning_bg: gdk::RGBA,
    pub info: gdk::RGBA,
    pub info_bg: gdk::RGBA,
    pub success: gdk::RGBA,
    pub danger: gdk::RGBA,
    pub danger_bg: gdk::RGBA,
}

const fn rgba(r: f32, g: f32, b: f32, a: f32) -> gdk::RGBA {
    gdk::RGBA::new(r, g, b, a)
}

const fn rgb(r: f32, g: f32, b: f32) -> gdk::RGBA {
    gdk::RGBA::new(r, g, b, 1.0)
}

impl Palette {
    /// True OLED black (`#000000`) Material 3 lavender dark palette.
    pub const DARK: Self = Self {
        bg: rgb(0.0, 0.0, 0.0),                    // #000000
        sidebar_bg: rgb(0.024, 0.024, 0.031),      // #060608
        header_bg: rgb(0.016, 0.016, 0.024),       // #040406
        surface: rgb(0.055, 0.055, 0.071),         // #0E0E12
        surface_high: rgb(0.086, 0.086, 0.110),    // #16161C
        surface_highest: rgb(0.125, 0.122, 0.157), // #201F28
        primary: rgb(0.796, 0.694, 0.996),         // #CBB1FE
        on_primary: rgb(0.118, 0.090, 0.184),      // #1E172F
        primary_container: rgb(0.298, 0.220, 0.514),
        on_primary_container: rgb(0.918, 0.871, 1.0),
        secondary_container: rgb(0.278, 0.251, 0.349), // #474059
        on_secondary_container: rgb(0.922, 0.890, 0.988),
        outline: rgb(0.267, 0.255, 0.3176),        // #444151
        outline_variant: rgb(0.145, 0.141, 0.180), // #25242E
        text: rgb(0.941, 0.929, 0.969),            // #F0EDF7
        text_secondary: rgb(0.745, 0.725, 0.788),
        text_muted: rgb(0.553, 0.533, 0.596),
        warning: rgb(1.0, 0.745, 0.369),
        warning_bg: rgba(1.0, 0.72, 0.30, 0.13),
        info: rgb(0.580, 0.780, 1.0),
        info_bg: rgba(0.58, 0.78, 1.0, 0.12),
        success: rgb(0.620, 0.875, 0.678),
        danger: rgb(0.961, 0.671, 0.671),
        danger_bg: rgba(0.95, 0.45, 0.45, 0.16),
    };

    /// Clean Material 3 + Adwaita light palette.
    pub const LIGHT: Self = Self {
        bg: rgb(0.957, 0.953, 0.973),              // #F4F3F8
        sidebar_bg: rgb(0.925, 0.918, 0.949),      // #ECEAF2
        header_bg: rgb(0.941, 0.933, 0.961),       // #F0EEF5
        surface: rgb(1.0, 1.0, 1.0),               // #FFFFFF
        surface_high: rgb(0.949, 0.941, 0.973),    // #F2F0F8
        surface_highest: rgb(0.902, 0.890, 0.941), // #E6E3F0
        primary: rgb(0.396, 0.290, 0.690),         // #654AB0
        on_primary: rgb(1.0, 1.0, 1.0),
        primary_container: rgb(0.914, 0.878, 1.0),
        on_primary_container: rgb(0.145, 0.075, 0.341),
        secondary_container: rgb(0.886, 0.859, 0.965),
        on_secondary_container: rgb(0.161, 0.114, 0.314),
        outline: rgb(0.620, 0.600, 0.675),
        outline_variant: rgb(0.847, 0.835, 0.882),
        text: rgb(0.125, 0.118, 0.165),
        text_secondary: rgb(0.322, 0.306, 0.380),
        text_muted: rgb(0.471, 0.455, 0.525),
        warning: rgb(0.737, 0.431, 0.0),
        warning_bg: rgba(0.95, 0.65, 0.15, 0.14),
        info: rgb(0.149, 0.431, 0.780),
        info_bg: rgba(0.20, 0.50, 0.90, 0.11),
        success: rgb(0.157, 0.529, 0.278),
        danger: rgb(0.737, 0.180, 0.204),
        danger_bg: rgba(0.82, 0.18, 0.20, 0.12),
    };

    pub const fn for_dark_mode(dark_mode: bool) -> Self {
        if dark_mode { Self::DARK } else { Self::LIGHT }
    }
}

/// Converts a `snappy_core::color::Color` (0..255) to `gdk::RGBA` (0.0..1.0).
pub fn to_gdk_rgba(c: Color) -> gdk::RGBA {
    gdk::RGBA::new(
        f32::from(c.r) / 255.0,
        f32::from(c.g) / 255.0,
        f32::from(c.b) / 255.0,
        f32::from(c.a) / 255.0,
    )
}

/// Returns `c` with its alpha multiplied/replaced by `alpha`.
pub fn rgba_with_alpha(c: gdk::RGBA, alpha: f32) -> gdk::RGBA {
    gdk::RGBA::new(c.red(), c.green(), c.blue(), alpha.clamp(0.0, 1.0))
}

fn css_rgba(c: gdk::RGBA) -> String {
    let r = (c.red() * 255.0).round() as u8;
    let g = (c.green() * 255.0).round() as u8;
    let b = (c.blue() * 255.0).round() as u8;
    format!("rgba({r}, {g}, {b}, {:.3})", c.alpha())
}

/// Generates a clean, warning-free GTK4 stylesheet for `dark_mode`.
pub fn build_css(dark_mode: bool) -> String {
    let p = Palette::for_dark_mode(dark_mode);
    let bg = css_rgba(p.bg);
    let sidebar = css_rgba(p.sidebar_bg);
    let header = css_rgba(p.header_bg);
    let surface = css_rgba(p.surface);
    let surface_high = css_rgba(p.surface_high);
    let surface_highest = css_rgba(p.surface_highest);
    let primary = css_rgba(p.primary);
    let on_primary = css_rgba(p.on_primary);
    let primary_container = css_rgba(p.primary_container);
    let on_primary_container = css_rgba(p.on_primary_container);
    let secondary_container = css_rgba(p.secondary_container);
    let on_secondary_container = css_rgba(p.on_secondary_container);
    let outline = css_rgba(p.outline);
    let outline_variant = css_rgba(p.outline_variant);
    let text = css_rgba(p.text);
    let text_secondary = css_rgba(p.text_secondary);
    let text_muted = css_rgba(p.text_muted);
    let warning = css_rgba(p.warning);
    let warning_bg = css_rgba(p.warning_bg);
    let info = css_rgba(p.info);
    let info_bg = css_rgba(p.info_bg);
    let success = css_rgba(p.success);
    let danger = css_rgba(p.danger);
    let danger_bg = css_rgba(p.danger_bg);
    let primary_sel = css_rgba(rgba_with_alpha(p.primary, 0.35));

    format!(
        r#"
window.app-window {{
    background-color: {bg};
    color: {text};
    border: 1px solid {outline_variant};
}}

.sidebar {{
    background-color: {sidebar};
}}

paned.root-split > separator {{
    background-color: {outline_variant};
    min-width: 1px;
    min-height: 1px;
    transition: background-color 140ms ease;
}}

paned.root-split > separator:hover,
paned.root-split > separator:active {{
    background-color: {primary};
}}

.header-bar {{
    background-color: {header};
    border-bottom: 1px solid {outline_variant};
    padding: 12px 18px;
}}

.brand-badge {{
    background-color: {primary};
    color: {on_primary};
    border-radius: 10px;
}}

.brand-title {{
    font-size: 15px;
    font-weight: 600;
    color: {text};
}}

.brand-version {{
    font-size: 11px;
    color: {text_muted};
}}

.header-title {{
    font-size: 17px;
    font-weight: 600;
    color: {text};
}}

.header-subtitle {{
    font-size: 12px;
    color: {text_muted};
}}

.section-title {{
    font-size: 15px;
    font-weight: 600;
    color: {text};
}}

.section-subtitle {{
    font-size: 12.5px;
    color: {text_muted};
}}

.row-title {{
    font-size: 14px;
    font-weight: 500;
    color: {text};
}}

.row-subtitle {{
    font-size: 12px;
    color: {text_muted};
}}

.dim-label {{
    color: {text_secondary};
    font-size: 12px;
}}

.muted-label {{
    color: {text_muted};
    font-size: 11px;
}}

.accent-label {{
    color: {primary};
    font-size: 12px;
    font-weight: 600;
}}

button.nav-pill {{
    background-image: none;
    background-color: transparent;
    color: {text_secondary};
    border: 1px solid transparent;
    border-radius: 12px;
    padding: 9px 12px;
    box-shadow: none;
    transition: background-color 140ms ease, color 140ms ease;
}}

button.nav-pill:hover {{
    background-color: {surface_high};
    color: {text};
}}

button.nav-pill.active {{
    background-color: {secondary_container};
    color: {on_secondary_container};
}}

button.nav-pill.active label {{
    color: {on_secondary_container};
    font-weight: 600;
}}

.pref-card {{
    background-color: {surface};
    border: 1px solid {outline_variant};
    border-radius: 16px;
}}

.pref-divider {{
    background-color: {outline_variant};
    min-height: 1px;
}}

.inset-card {{
    background-color: {surface_high};
    border: 1px solid {outline_variant};
    border-radius: 12px;
    padding: 10px 12px;
}}

.pinned-row-card {{
    background-color: {surface_high};
    border: 1px solid {outline_variant};
    border-radius: 12px;
    padding: 10px 14px;
}}

.badge-pill {{
    background-color: {secondary_container};
    color: {on_secondary_container};
    border: 1px solid {outline_variant};
    border-radius: 999px;
    padding: 2px 8px;
    font-size: 11px;
    font-weight: 600;
}}

.badge-primary {{
    background-color: {primary};
    color: {on_primary};
    border-radius: 999px;
    padding: 2px 8px;
    font-size: 11px;
    font-weight: 700;
}}

.status-dot {{
    min-width: 8px;
    min-height: 8px;
    border-radius: 999px;
}}

.status-dot.running {{
    background-color: {success};
}}

.status-dot.stopped {{
    background-color: {text_muted};
}}

.status-dot.warning {{
    background-color: {warning};
}}

.segmented-track {{
    background-color: {surface_highest};
    border: 1px solid {outline_variant};
    border-radius: 999px;
    padding: 3px;
    min-height: 32px;
}}

button.segmented-pill {{
    background-image: none;
    background-color: transparent;
    color: {text_secondary};
    border: none;
    border-radius: 999px;
    padding: 5px 12px;
    box-shadow: none;
    font-size: 12.5px;
    transition: background-color 140ms ease, color 140ms ease;
}}

button.segmented-pill:hover {{
    background-color: {surface_high};
    color: {text};
}}

button.segmented-pill:checked {{
    background-color: {secondary_container};
    color: {on_secondary_container};
    font-weight: 600;
}}

button.tonal-pill {{
    background-image: none;
    background-color: {surface_highest};
    color: {text};
    border: 1px solid {outline_variant};
    border-radius: 999px;
    padding: 6px 12px;
    font-size: 12px;
    box-shadow: none;
    transition: background-color 120ms ease, border-color 120ms ease;
}}

button.tonal-pill:hover {{
    background-color: {secondary_container};
    color: {on_secondary_container};
    border-color: {outline};
}}

button.tonal-pill:disabled {{
    opacity: 0.48;
}}

button.primary-pill {{
    background-image: none;
    background-color: {primary};
    color: {on_primary};
    border: 1px solid {primary};
    border-radius: 999px;
    padding: 6px 14px;
    font-size: 12px;
    font-weight: 600;
    box-shadow: none;
    transition: opacity 120ms ease, background-color 120ms ease;
}}

button.primary-pill:hover {{
    opacity: 0.92;
}}

button.primary-pill.soft-disabled {{
    background-color: {surface_highest};
    color: {text_muted};
    border-color: {outline_variant};
}}

button.primary-pill.toast-error {{
    background-color: {danger_bg};
    color: {danger};
    border-color: {danger};
}}

button.close-btn {{
    background-image: none;
    background-color: transparent;
    color: {text_secondary};
    border: none;
    border-radius: 999px;
    padding: 6px 8px;
    box-shadow: none;
}}

button.close-btn:hover {{
    background-color: {danger_bg};
    color: {danger};
}}

button.icon-action-btn {{
    background-image: none;
    background-color: transparent;
    color: {text_secondary};
    border: 1px solid transparent;
    border-radius: 999px;
    min-width: 30px;
    min-height: 30px;
    padding: 0;
    box-shadow: none;
}}

button.icon-action-btn:hover {{
    background-color: {surface_highest};
    color: {text};
}}

button.icon-action-btn.active {{
    background-color: {primary_container};
    color: {primary};
    border-color: {primary};
}}

button.icon-action-btn.danger:hover {{
    background-color: {danger_bg};
    color: {danger};
}}

button.chip-btn {{
    background-image: none;
    background-color: {surface_high};
    color: {text_secondary};
    border: 1px solid {outline_variant};
    border-radius: 999px;
    padding: 5px 10px;
    font-size: 11.5px;
    box-shadow: none;
}}

button.chip-btn:hover {{
    background-color: {surface_highest};
    color: {text};
}}

button.chip-btn.selected {{
    background-color: {primary_container};
    color: {on_primary_container};
    border-color: {primary};
}}

button.preset-card {{
    background-image: none;
    background-color: {surface_high};
    color: {text};
    border: 1px solid {outline_variant};
    border-radius: 12px;
    padding: 10px 6px;
    box-shadow: none;
}}

button.preset-card:hover {{
    background-color: {surface_highest};
    border-color: {outline};
}}

button.preset-card.selected {{
    background-color: {secondary_container};
    color: {on_secondary_container};
    border: 2px solid {primary};
}}

button.picker-trigger {{
    background-image: none;
    background-color: {surface_high};
    color: {text};
    border: 1px solid {outline_variant};
    border-radius: 10px;
    padding: 7px 12px;
    box-shadow: none;
}}

button.picker-trigger:hover {{
    background-color: {surface_highest};
    border-color: {outline};
}}

button.picker-trigger.open {{
    background-color: {secondary_container};
    color: {on_secondary_container};
    border: 2px solid {primary};
}}

button.picker-item {{
    background-image: none;
    background-color: transparent;
    color: {text_secondary};
    border: none;
    border-radius: 8px;
    padding: 7px 10px;
    box-shadow: none;
}}

button.picker-item:hover {{
    background-color: {surface_highest};
    color: {text};
}}

button.picker-item.selected {{
    background-color: {secondary_container};
    color: {on_secondary_container};
    font-weight: 600;
}}

button.color-swatch-btn {{
    background-image: none;
    border: 1px solid {outline};
    border-radius: 8px;
    min-width: 28px;
    min-height: 28px;
    padding: 0;
    box-shadow: none;
}}

button.color-swatch-btn.expanded {{
    border: 2px solid {primary};
}}

entry.text-entry,
entry.numeric-entry {{
    background-color: {surface_high};
    color: {text};
    border: 1px solid {outline_variant};
    border-radius: 10px;
    padding: 6px 10px;
    font-size: 13px;
    caret-color: {primary};
}}

entry.numeric-entry {{
    background-color: {surface_highest};
    border-radius: 8px;
    padding: 4px 8px;
    font-size: 12.5px;
}}

entry.text-entry:focus-within,
entry.numeric-entry:focus-within {{
    border: 2px solid {primary};
    outline: none;
}}

entry.text-entry.invalid,
entry.numeric-entry.invalid {{
    border: 2px solid {danger};
}}

entry selection {{
    background-color: {primary_sel};
    color: {text};
}}

.warning-banner {{
    background-color: {warning_bg};
    border: 1px solid {warning};
    border-radius: 12px;
    color: {warning};
    padding: 10px 14px;
}}

.info-banner {{
    background-color: {info_bg};
    border: 1px solid {info};
    border-radius: 12px;
    color: {info};
    padding: 10px 14px;
}}

.monogram-badge {{
    background-color: {surface_highest};
    border: 1px solid {outline_variant};
    border-radius: 8px;
    color: {primary};
    font-weight: 700;
}}

scrollbar slider {{
    background-color: {outline_variant};
    border-radius: 999px;
    min-width: 6px;
    min-height: 6px;
}}

scrollbar slider:hover {{
    background-color: {outline};
}}
"#
    )
}
