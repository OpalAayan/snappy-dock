//! Configuration enums and structs for Snappy Dock.

use std::collections::BTreeMap;

use crate::color::Color;

/// Screen edge where the dock is anchored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Position {
    #[default]
    Bottom,
    Top,
    Left,
    Right,
}

impl Position {
    /// Returns `true` for `Left` and `Right` vertical docks.
    pub const fn is_vertical(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }

    /// Returns `true` for `Top` and `Bottom` horizontal docks.
    pub const fn is_horizontal(self) -> bool {
        !self.is_vertical()
    }
}

/// Dock alignment along the anchored screen edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Alignment {
    #[default]
    Center,
    Start,
    End,
}

/// `wlr-layer-shell` layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Layer {
    Background,
    Bottom,
    Top,
    #[default]
    Overlay,
}

/// Exclusive zone configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExclusiveZone {
    #[default]
    Off,
    Auto,
    Fixed(u32),
}

/// Auto-hide behavior mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AutoHideMode {
    #[default]
    Never,
    Always,
    Dodge,
}

impl AutoHideMode {
    /// Returns `true` when the dock may auto-hide (`Always` or `Dodge`).
    pub const fn is_enabled(self) -> bool {
        !matches!(self, Self::Never)
    }
}

/// Window manager / compositor backend selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WmKind {
    #[default]
    Auto,
    Hyprland,
    Sway,
    Niri,
    Mango,
}

/// Dock animation mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DockMode {
    #[default]
    Static,
    Snappy,
}

/// Magnification falloff curve for `Snappy` mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MagnificationCurve {
    #[default]
    Gaussian,
    Cosine,
    Cubic,
    Linear,
}

/// Placement of the launcher button inside the dock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LauncherPos {
    #[default]
    Start,
    End,
    None,
}

/// Font weight for dock UI text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FontWeight {
    Light,
    Normal,
    Medium,
    SemiBold,
    #[default]
    Bold,
}

/// Outer screen-edge margins in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Margins {
    pub top: u32,
    pub bottom: u32,
    pub left: u32,
    pub right: u32,
}

impl Default for Margins {
    fn default() -> Self {
        Self {
            top: 0,
            bottom: 5,
            left: 0,
            right: 0,
        }
    }
}

/// Resolved theme colors and geometry styling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeConfig {
    pub bg: Color,
    pub border_color: Color,
    pub border_width: u32,
    pub radius: u32,
    pub dot_running: Color,
    pub dot_active: Color,
    pub accent: Color,
    pub text_color: Color,
    pub icon_hover_bg: Color,
    pub launcher_hover_bg: Color,
    pub menu_bg: Color,
    pub menu_border: Color,
    pub menu_hover_bg: Color,
    pub menu_text_color: Color,
    pub menu_accent: Color,
    pub menu_separator: Color,
}

impl Default for ThemeConfig {
    fn default() -> Self {
        Self {
            bg: Color::from_rgba_f32(0.07, 0.07, 0.11, 0.78),
            border_color: Color::from_rgba_f32(1.0, 1.0, 1.0, 0.08),
            border_width: 1,
            radius: 16,
            dot_running: Color::from_rgba_f32(1.0, 1.0, 1.0, 0.55),
            dot_active: Color::from_rgb(0xcb, 0xa6, 0xf7),
            accent: Color::from_rgb(0xcb, 0xa6, 0xf7),
            text_color: Color::from_rgb(0xcd, 0xd6, 0xf4),
            icon_hover_bg: Color::from_rgba_f32(1.0, 1.0, 1.0, 0.10),
            launcher_hover_bg: Color::from_rgba(255, 255, 255, 0x24),
            menu_bg: Color::from_rgba_f32(0.08, 0.08, 0.13, 0.92),
            menu_border: Color::from_rgba_f32(1.0, 1.0, 1.0, 0.10),
            menu_hover_bg: Color::from_rgba_f32(1.0, 1.0, 1.0, 0.08),
            menu_text_color: Color::from_rgb(0xcd, 0xd6, 0xf4),
            menu_accent: Color::from_rgb(0xcb, 0xa6, 0xf7),
            menu_separator: Color::from_rgba_f32(1.0, 1.0, 1.0, 0.06),
        }
    }
}

/// Complete runtime configuration for Snappy Dock.
#[derive(Debug, Clone, PartialEq)]
pub struct DockConfig {
    pub position: Position,
    pub alignment: Alignment,
    pub icon_size: u32,
    pub icon_theme: String,
    pub icon_fallback: String,
    pub layer: Layer,
    pub full_width: bool,
    pub exclusive_zone: ExclusiveZone,
    pub margins: Margins,
    pub autohide_mode: AutoHideMode,
    pub wm: WmKind,
    pub curve: MagnificationCurve,
    pub launcher_cmd: String,
    pub launcher_pos: LauncherPos,
    pub launcher_icon: String,
    pub launcher_icon_size: u32,
    pub launcher_hover_bg: bool,
    pub launcher_hover_bg_size: u32,
    pub icon_hover_bg: bool,
    pub font_family: String,
    pub font_weight: FontWeight,
    pub workspace_count: u32,
    pub hotspot_delay: u32,
    pub mode: DockMode,
    pub spread: u32,
    pub icon_spacing: u32,
    pub magnification: f64,
    pub rise_spacing: f64,
    pub theme: ThemeConfig,
    pub icon_overrides: BTreeMap<String, String>,
}

impl Default for DockConfig {
    fn default() -> Self {
        Self {
            position: Position::Bottom,
            alignment: Alignment::Center,
            icon_size: 48,
            icon_theme: String::new(),
            icon_fallback: "application-x-executable".to_string(),
            layer: Layer::Overlay,
            full_width: false,
            exclusive_zone: ExclusiveZone::Off,
            margins: Margins::default(),
            autohide_mode: AutoHideMode::Never,
            wm: WmKind::Auto,
            curve: MagnificationCurve::Gaussian,
            launcher_cmd: "fuzzel".to_string(),
            launcher_pos: LauncherPos::Start,
            launcher_icon: "dots".to_string(),
            launcher_icon_size: 0,
            launcher_hover_bg: true,
            launcher_hover_bg_size: 0,
            icon_hover_bg: true,
            font_family: "Sans".to_string(),
            font_weight: FontWeight::Bold,
            workspace_count: 5,
            hotspot_delay: 300,
            mode: DockMode::Static,
            spread: 3,
            icon_spacing: 2,
            magnification: 0.78,
            rise_spacing: 0.5,
            theme: ThemeConfig::default(),
            icon_overrides: BTreeMap::new(),
        }
    }
}

impl DockConfig {
    /// Looks up a configured `[IconOverrides]` entry case-insensitively by window class.
    pub fn get_icon_override(&self, class_name: &str) -> Option<&str> {
        let key = class_name.trim().to_ascii_lowercase();
        self.icon_overrides.get(&key).map(String::as_str)
    }
}

/// Result of parsing and validating a configuration file or string.
#[derive(Debug, Clone, PartialEq)]
pub struct ConfigLoadResult {
    pub config: DockConfig,
    pub warnings: Vec<String>,
}
