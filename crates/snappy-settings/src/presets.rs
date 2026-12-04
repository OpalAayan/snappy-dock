//! Curated dock and context-menu color presets matching Snappy Dock's classic palettes.

use snappy_core::color::Color;
use snappy_core::config::ThemeConfig;

/// Named visual theme preset with preview swatch metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemePreset {
    pub id: &'static str,
    pub name: &'static str,
    pub swatch_bg: &'static str,
    pub swatch_accent: &'static str,
    bg: &'static str,
    border_color: &'static str,
    border_width: u32,
    radius: u32,
    dot_running: &'static str,
    dot_active: &'static str,
    accent: &'static str,
    text_color: &'static str,
    icon_hover_bg: &'static str,
    launcher_hover_bg: &'static str,
    menu_bg: &'static str,
    menu_border: &'static str,
    menu_hover_bg: &'static str,
    menu_text_color: &'static str,
    menu_accent: &'static str,
    menu_separator: &'static str,
}

impl ThemePreset {
    /// Applies all preset values onto `theme`.
    pub fn apply_to(&self, theme: &mut ThemeConfig) {
        if let Ok(c) = Color::parse(self.bg) {
            theme.bg = c;
        }
        if let Ok(c) = Color::parse(self.border_color) {
            theme.border_color = c;
        }
        theme.border_width = self.border_width;
        theme.radius = self.radius;
        if let Ok(c) = Color::parse(self.dot_running) {
            theme.dot_running = c;
        }
        if let Ok(c) = Color::parse(self.dot_active) {
            theme.dot_active = c;
        }
        if let Ok(c) = Color::parse(self.accent) {
            theme.accent = c;
        }
        if let Ok(c) = Color::parse(self.text_color) {
            theme.text_color = c;
        }
        if let Ok(c) = Color::parse(self.icon_hover_bg) {
            theme.icon_hover_bg = c;
        }
        if let Ok(c) = Color::parse(self.launcher_hover_bg) {
            theme.launcher_hover_bg = c;
        }
        if let Ok(c) = Color::parse(self.menu_bg) {
            theme.menu_bg = c;
        }
        if let Ok(c) = Color::parse(self.menu_border) {
            theme.menu_border = c;
        }
        if let Ok(c) = Color::parse(self.menu_hover_bg) {
            theme.menu_hover_bg = c;
        }
        if let Ok(c) = Color::parse(self.menu_text_color) {
            theme.menu_text_color = c;
        }
        if let Ok(c) = Color::parse(self.menu_accent) {
            theme.menu_accent = c;
        }
        if let Ok(c) = Color::parse(self.menu_separator) {
            theme.menu_separator = c;
        }
    }

    /// Returns `true` when `theme` currently matches this preset's key dock palette.
    pub fn matches(&self, theme: &ThemeConfig) -> bool {
        Color::parse(self.bg).is_ok_and(|c| c == theme.bg)
            && Color::parse(self.accent).is_ok_and(|c| c == theme.accent)
            && theme.radius == self.radius
    }
}

/// Returns all 10 curated Snappy Dock presets.
pub const PRESETS: &[ThemePreset] = &[
    ThemePreset {
        id: "catppuccin-mocha",
        name: "Mocha",
        swatch_bg: "#1E1E2E",
        swatch_accent: "#9DC2F9",
        bg: "#1E1E2EE6",
        border_color: "#C1E6FF26",
        border_width: 1,
        radius: 16,
        dot_running: "#A6ADC8AA",
        dot_active: "#9DC2F9",
        accent: "#9DC2F9",
        text_color: "#CDD6F4",
        icon_hover_bg: "#9DC2F926",
        launcher_hover_bg: "#9DC2F933",
        menu_bg: "#1E1E2EFA",
        menu_border: "#C1E6FF33",
        menu_hover_bg: "#31324480",
        menu_text_color: "#CDD6F4",
        menu_accent: "#9DC2F9",
        menu_separator: "#31324480",
    },
    ThemePreset {
        id: "catppuccin-latte",
        name: "Latte",
        swatch_bg: "#DCE0E8",
        swatch_accent: "#8839EF",
        bg: "#DCE0E8D9",
        border_color: "#8839EF33",
        border_width: 1,
        radius: 16,
        dot_running: "#6C6F8599",
        dot_active: "#8839EF",
        accent: "#8839EF",
        text_color: "#4C4F69",
        icon_hover_bg: "#8839EF1A",
        launcher_hover_bg: "#8839EF26",
        menu_bg: "#EFF1F5FA",
        menu_border: "#8839EF33",
        menu_hover_bg: "#8839EF1A",
        menu_text_color: "#4C4F69",
        menu_accent: "#8839EF",
        menu_separator: "#CCD0DA80",
    },
    ThemePreset {
        id: "dracula",
        name: "Dracula",
        swatch_bg: "#282A36",
        swatch_accent: "#AB76F5",
        bg: "#282A36E6",
        border_color: "#AB76F533",
        border_width: 1,
        radius: 14,
        dot_running: "#6272A4CC",
        dot_active: "#AB76F5",
        accent: "#AB76F5",
        text_color: "#F8F8F2",
        icon_hover_bg: "#AB76F526",
        launcher_hover_bg: "#AB76F533",
        menu_bg: "#282A36FA",
        menu_border: "#AB76F533",
        menu_hover_bg: "#44475A80",
        menu_text_color: "#F8F8F2",
        menu_accent: "#AB76F5",
        menu_separator: "#44475A80",
    },
    ThemePreset {
        id: "nord",
        name: "Nord",
        swatch_bg: "#2E3440",
        swatch_accent: "#5E81AC",
        bg: "#2E3440E6",
        border_color: "#5E81AC26",
        border_width: 1,
        radius: 12,
        dot_running: "#D8DEE999",
        dot_active: "#5E81AC",
        accent: "#5E81AC",
        text_color: "#ECEFF4",
        icon_hover_bg: "#5E81AC26",
        launcher_hover_bg: "#5E81AC33",
        menu_bg: "#2E3440FA",
        menu_border: "#5E81AC33",
        menu_hover_bg: "#3B425280",
        menu_text_color: "#ECEFF4",
        menu_accent: "#5E81AC",
        menu_separator: "#3B425280",
    },
    ThemePreset {
        id: "tokyo-night",
        name: "Tokyo Night",
        swatch_bg: "#24283B",
        swatch_accent: "#F7768E",
        bg: "#24283BE6",
        border_color: "#F7768E26",
        border_width: 1,
        radius: 14,
        dot_running: "#7AA2F7AA",
        dot_active: "#F7768E",
        accent: "#F7768E",
        text_color: "#FFFFFF",
        icon_hover_bg: "#F7768E26",
        launcher_hover_bg: "#F7768E33",
        menu_bg: "#1F2335FA",
        menu_border: "#F7768E33",
        menu_hover_bg: "#41486880",
        menu_text_color: "#FFFFFF",
        menu_accent: "#F7768E",
        menu_separator: "#41486880",
    },
    ThemePreset {
        id: "rose-pine",
        name: "Rosé Pine",
        swatch_bg: "#1F1D2E",
        swatch_accent: "#EBBCBA",
        bg: "#1F1D2EE6",
        border_color: "#EBBCBA26",
        border_width: 1,
        radius: 16,
        dot_running: "#908CAAAA",
        dot_active: "#EBBCBA",
        accent: "#EBBCBA",
        text_color: "#E0DEF4",
        icon_hover_bg: "#EBBCBA26",
        launcher_hover_bg: "#EBBCBA33",
        menu_bg: "#191724FA",
        menu_border: "#EBBCBA33",
        menu_hover_bg: "#26233A80",
        menu_text_color: "#E0DEF4",
        menu_accent: "#EBBCBA",
        menu_separator: "#26233A80",
    },
    ThemePreset {
        id: "gruvbox",
        name: "Gruvbox",
        swatch_bg: "#282828",
        swatch_accent: "#FE8019",
        bg: "#282828E6",
        border_color: "#FE801926",
        border_width: 1,
        radius: 12,
        dot_running: "#A8998499",
        dot_active: "#FE8019",
        accent: "#FE8019",
        text_color: "#EBDBB2",
        icon_hover_bg: "#FE801926",
        launcher_hover_bg: "#FE801933",
        menu_bg: "#282828FA",
        menu_border: "#FE801933",
        menu_hover_bg: "#3C383680",
        menu_text_color: "#EBDBB2",
        menu_accent: "#FE8019",
        menu_separator: "#3C383680",
    },
    ThemePreset {
        id: "cyberpunk",
        name: "Cyberpunk",
        swatch_bg: "#0A0A12",
        swatch_accent: "#00FFF9",
        bg: "#0A0A12E6",
        border_color: "#00FFF926",
        border_width: 1,
        radius: 8,
        dot_running: "#FF00FF80",
        dot_active: "#00FFF9",
        accent: "#00FFF9",
        text_color: "#FFFFFF",
        icon_hover_bg: "#00FFF91A",
        launcher_hover_bg: "#00FFF926",
        menu_bg: "#0A0A12FA",
        menu_border: "#00FFF933",
        menu_hover_bg: "#1A1A2E80",
        menu_text_color: "#FFFFFF",
        menu_accent: "#00FFF9",
        menu_separator: "#1A1A2E80",
    },
    ThemePreset {
        id: "macos",
        name: "macOS Glass",
        swatch_bg: "#1A1A1A",
        swatch_accent: "#FFFFFF",
        bg: "#0000004D",
        border_color: "#FFFFFF33",
        border_width: 1,
        radius: 18,
        dot_running: "#FFFFFF80",
        dot_active: "#FFFFFFCC",
        accent: "#FFFFFF",
        text_color: "#FFFFFF",
        icon_hover_bg: "#FFFFFF1A",
        launcher_hover_bg: "#FFFFFF26",
        menu_bg: "#1E1E1EFA",
        menu_border: "#FFFFFF26",
        menu_hover_bg: "#FFFFFF1A",
        menu_text_color: "#FFFFFF",
        menu_accent: "#007AFF",
        menu_separator: "#FFFFFF1A",
    },
    ThemePreset {
        id: "stormlight",
        name: "Stormlight",
        swatch_bg: "#303446",
        swatch_accent: "#F7F36D",
        bg: "#303446E6",
        border_color: "#F7F36D26",
        border_width: 1,
        radius: 14,
        dot_running: "#838BA7AA",
        dot_active: "#F7F36D",
        accent: "#F7F36D",
        text_color: "#FFFFFF",
        icon_hover_bg: "#F7F36D1A",
        launcher_hover_bg: "#F7F36D26",
        menu_bg: "#292C3CFA",
        menu_border: "#F7F36D33",
        menu_hover_bg: "#41455980",
        menu_text_color: "#FFFFFF",
        menu_accent: "#F7F36D",
        menu_separator: "#41455980",
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_presets_parse_and_roundtrip_cleanly() {
        for preset in PRESETS {
            assert!(Color::parse(preset.swatch_bg).is_ok(), "{}", preset.id);
            assert!(Color::parse(preset.swatch_accent).is_ok(), "{}", preset.id);

            let mut theme = ThemeConfig::default();
            preset.apply_to(&mut theme);
            assert!(
                preset.matches(&theme),
                "preset {} should match after apply_to",
                preset.id
            );
        }
    }
}
