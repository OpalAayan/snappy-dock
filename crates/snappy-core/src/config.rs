//! Backwards-compatible `config.ini` parser, validator, and configuration types.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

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
    pub contract_delay: u32,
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
            contract_delay: 0,
            theme: ThemeConfig::default(),
            icon_overrides: BTreeMap::new(),
        }
    }
}

/// Result of parsing and validating a configuration file or string.
#[derive(Debug, Clone, PartialEq)]
pub struct ConfigLoadResult {
    pub config: DockConfig,
    pub warnings: Vec<String>,
}

impl DockConfig {
    /// Looks up a configured `[IconOverrides]` entry case-insensitively by window class.
    pub fn get_icon_override(&self, class_name: &str) -> Option<&str> {
        let key = class_name.trim().to_ascii_lowercase();
        self.icon_overrides.get(&key).map(String::as_str)
    }

    /// Parses an INI configuration string into a validated `DockConfig` and collects warnings.
    pub fn parse_ini_str(content: &str) -> ConfigLoadResult {
        let mut cfg = DockConfig::default();
        let mut warnings = Vec::new();
        let mut tracker = ParseTracker::default();
        let mut section = String::new();

        for (idx, raw_line) in content.lines().enumerate() {
            let line_no = idx + 1;
            let trimmed = raw_line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
                continue;
            }

            if let Some(rest) = trimmed.strip_prefix('[') {
                if let Some(end) = rest.find(']') {
                    section = rest[..end].trim().to_ascii_lowercase();
                } else {
                    push_warn(
                        &mut warnings,
                        format!("line {line_no}: malformed section header {trimmed:?}"),
                    );
                }
                continue;
            }

            let Some((raw_key, raw_val)) = trimmed.split_once('=') else {
                push_warn(
                    &mut warnings,
                    format!("line {line_no}: ignoring line without '=': {trimmed:?}"),
                );
                continue;
            };

            let key = raw_key.trim();
            let val = raw_val.trim();
            apply_ini_entry(
                &mut cfg,
                &mut tracker,
                &mut warnings,
                line_no,
                &section,
                key,
                val,
            );
        }

        finalize_config(&mut cfg, &tracker, &mut warnings);
        ConfigLoadResult {
            config: cfg,
            warnings,
        }
    }

    /// Loads and validates `config.ini` from `path`.
    ///
    /// Missing files return defaults with zero warnings.
    pub fn load_from_path(path: &Path) -> ConfigLoadResult {
        match fs::read_to_string(path) {
            Ok(contents) => {
                tracing::info!("Loading config: {}", path.display());
                Self::parse_ini_str(&contents)
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => ConfigLoadResult {
                config: DockConfig::default(),
                warnings: Vec::new(),
            },
            Err(err) => {
                let mut warnings = Vec::new();
                push_warn(
                    &mut warnings,
                    format!("Failed to read config {}: {err}; using defaults", path.display()),
                );
                ConfigLoadResult {
                    config: DockConfig::default(),
                    warnings,
                }
            }
        }
    }

    /// Serializes this configuration into a clean, canonical INI string compatible with
    /// [`Self::parse_ini_str`].
    pub fn to_ini_string(&self) -> String {
        use std::fmt::Write as _;

        let mut out = String::with_capacity(2048);
        let _ = writeln!(out, "# Snappy Dock configuration");
        let _ = writeln!(out, "# Managed by snappy-settings (or edit manually)");
        let _ = writeln!(out);
        let _ = writeln!(out, "[Dock]");
        let _ = writeln!(out, "WM={}", match self.wm {
            WmKind::Auto => "auto",
            WmKind::Hyprland => "hyprland",
            WmKind::Sway => "sway",
            WmKind::Niri => "niri",
            WmKind::Mango => "mango",
        });
        let _ = writeln!(out, "Position={}", match self.position {
            Position::Bottom => "bottom",
            Position::Top => "top",
            Position::Left => "left",
            Position::Right => "right",
        });
        let _ = writeln!(out, "Alignment={}", match self.alignment {
            Alignment::Center => "center",
            Alignment::Start => "start",
            Alignment::End => "end",
        });
        let _ = writeln!(out, "Layer={}", match self.layer {
            Layer::Background => "background",
            Layer::Bottom => "bottom",
            Layer::Top => "top",
            Layer::Overlay => "overlay",
        });
        let _ = writeln!(out, "FullWidth={}", self.full_width);
        match self.exclusive_zone {
            ExclusiveZone::Off => {
                let _ = writeln!(out, "ExclusiveZone=false");
                let _ = writeln!(out, "ExclusiveZoneValue=0");
            }
            ExclusiveZone::Auto => {
                let _ = writeln!(out, "ExclusiveZone=auto");
                let _ = writeln!(out, "ExclusiveZoneValue=0");
            }
            ExclusiveZone::Fixed(px) => {
                let _ = writeln!(out, "ExclusiveZone=true");
                let _ = writeln!(out, "ExclusiveZoneValue={px}");
            }
        }
        let _ = writeln!(out, "AutoHideMode={}", match self.autohide_mode {
            AutoHideMode::Never => "never",
            AutoHideMode::Always => "always",
            AutoHideMode::Dodge => "dodge",
        });
        let _ = writeln!(out, "HotspotDelay={}", self.hotspot_delay);
        let _ = writeln!(out, "LauncherCmd={}", self.launcher_cmd.trim());
        let _ = writeln!(out, "LauncherPos={}", match self.launcher_pos {
            LauncherPos::Start => "start",
            LauncherPos::End => "end",
            LauncherPos::None => "none",
        });
        let _ = writeln!(out, "LauncherIcon={}", self.launcher_icon);
        let _ = writeln!(out, "LauncherIconSize={}", self.launcher_icon_size);
        let _ = writeln!(out, "LauncherHoverBg={}", self.launcher_hover_bg);
        let _ = writeln!(out, "LauncherHoverBgSize={}", self.launcher_hover_bg_size);
        let _ = writeln!(out, "IconHoverBg={}", self.icon_hover_bg);
        let _ = writeln!(out, "WorkspaceCount={}", self.workspace_count);
        let _ = writeln!(out, "Mode={}", match self.mode {
            DockMode::Static => "static",
            DockMode::Snappy => "snappy",
        });
        let _ = writeln!(out, "Curve={}", match self.curve {
            MagnificationCurve::Gaussian => "gaussian",
            MagnificationCurve::Cosine => "cosine",
            MagnificationCurve::Cubic => "cubic",
            MagnificationCurve::Linear => "linear",
        });
        let _ = writeln!(out, "Magnification={:.2}", self.magnification.clamp(0.0, 2.0));
        let _ = writeln!(out, "Spread={}", self.spread.clamp(1, 6));
        let _ = writeln!(out, "IconSpacing={}", self.icon_spacing);
        let _ = writeln!(out, "RiseSpacing={:.2}", self.rise_spacing.clamp(0.0, 2.0));
        let _ = writeln!(out, "ContractDelay={}", self.contract_delay.min(2000));

        let _ = writeln!(out);
        let _ = writeln!(out, "[Icons]");
        let _ = writeln!(out, "IconSize={}", self.icon_size.clamp(8, 256));
        let theme_val = self.icon_theme.trim();
        let _ = writeln!(
            out,
            "Theme={}",
            if theme_val.is_empty() { "default" } else { theme_val }
        );
        let fallback_val = self.icon_fallback.trim();
        let _ = writeln!(
            out,
            "Fallback={}",
            if fallback_val.is_empty() {
                "application-x-executable"
            } else {
                fallback_val
            }
        );

        let _ = writeln!(out);
        let _ = writeln!(out, "[Margins]");
        let _ = writeln!(out, "Top={}", self.margins.top);
        let _ = writeln!(out, "Bottom={}", self.margins.bottom);
        let _ = writeln!(out, "Left={}", self.margins.left);
        let _ = writeln!(out, "Right={}", self.margins.right);

        let _ = writeln!(out);
        let _ = writeln!(out, "[Font]");
        let _ = writeln!(out, "Family={}", self.font_family.trim());
        let _ = writeln!(out, "Weight={}", match self.font_weight {
            FontWeight::Light => "Light",
            FontWeight::Normal => "Normal",
            FontWeight::Medium => "Medium",
            FontWeight::SemiBold => "SemiBold",
            FontWeight::Bold => "Bold",
        });

        let _ = writeln!(out);
        let _ = writeln!(out, "[Theme]");
        let _ = writeln!(out, "Background={}", self.theme.bg.to_hex_string());
        let _ = writeln!(out, "BorderColor={}", self.theme.border_color.to_hex_string());
        let _ = writeln!(out, "BorderWidth={}", self.theme.border_width);
        let _ = writeln!(out, "Radius={}", self.theme.radius);
        let _ = writeln!(out, "DotRunning={}", self.theme.dot_running.to_hex_string());
        let _ = writeln!(out, "DotActive={}", self.theme.dot_active.to_hex_string());
        let _ = writeln!(out, "AccentColor={}", self.theme.accent.to_hex_string());
        let _ = writeln!(out, "TextColor={}", self.theme.text_color.to_hex_string());
        let _ = writeln!(out, "IconHoverBg={}", self.theme.icon_hover_bg.to_hex_string());
        let _ = writeln!(
            out,
            "LauncherHoverBg={}",
            self.theme.launcher_hover_bg.to_hex_string()
        );
        let _ = writeln!(out, "MenuBg={}", self.theme.menu_bg.to_hex_string());
        let _ = writeln!(out, "MenuBorder={}", self.theme.menu_border.to_hex_string());
        let _ = writeln!(out, "MenuHoverBg={}", self.theme.menu_hover_bg.to_hex_string());
        let _ = writeln!(
            out,
            "MenuTextColor={}",
            self.theme.menu_text_color.to_hex_string()
        );
        let _ = writeln!(out, "MenuAccent={}", self.theme.menu_accent.to_hex_string());
        let _ = writeln!(
            out,
            "MenuSeparator={}",
            self.theme.menu_separator.to_hex_string()
        );

        if !self.icon_overrides.is_empty() {
            let _ = writeln!(out);
            let _ = writeln!(out, "[IconOverrides]");
            for (class_name, override_val) in &self.icon_overrides {
                let _ = writeln!(out, "{class_name}={override_val}");
            }
        }

        out
    }

    /// Atomically writes this configuration as `config.ini` (temp file + rename).
    pub fn save_to_path(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }

        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("config.ini");
        let tmp_path = parent.join(format!(".{file_name}.tmp.{}", std::process::id()));

        let content = self.to_ini_string();
        if let Err(err) = (|| -> io::Result<()> {
            let mut file = fs::File::create(&tmp_path)?;
            io::Write::write_all(&mut file, content.as_bytes())?;
            file.sync_all()?;
            fs::rename(&tmp_path, path)?;
            Ok(())
        })() {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }

        Ok(())
    }
}

/// Resolves the `config.ini` path from `XDG_CONFIG_HOME` and `HOME`.
pub fn resolve_config_path(
    xdg_config_home: Option<&OsStr>,
    home: Option<&OsStr>,
) -> Option<PathBuf> {
    if let Some(xdg) = xdg_config_home.filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(xdg).join("snappy-dock").join("config.ini"));
    }
    home.filter(|v| !v.is_empty())
        .map(|h| PathBuf::from(h).join(".config").join("snappy-dock").join("config.ini"))
}

/// Returns the default user `config.ini` path from environment variables.
pub fn default_config_path() -> Option<PathBuf> {
    resolve_config_path(
        std::env::var_os("XDG_CONFIG_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
    )
}

#[derive(Default)]
struct ParseTracker {
    autohide_legacy: Option<bool>,
    autohide_mode_explicit: Option<AutoHideMode>,
    ez_state: Option<ExclusiveZoneParse>,
    ez_value: Option<ExclusiveZoneValueParse>,
    set_bg: bool,
    set_border: bool,
    set_icon_hover_bg: bool,
    set_text_color: bool,
    set_accent: bool,
    set_menu_bg: bool,
    set_menu_border: bool,
    set_menu_hover_bg: bool,
    set_menu_text_color: bool,
    set_menu_accent: bool,
    set_menu_separator: bool,
}

#[derive(Clone, Copy)]
enum ExclusiveZoneParse {
    Off,
    BoolTrue,
    Auto,
    Fixed(u32),
}

#[derive(Clone, Copy)]
enum ExclusiveZoneValueParse {
    Auto,
    Fixed(u32),
}

fn push_warn(warnings: &mut Vec<String>, msg: String) {
    tracing::warn!("{msg}");
    warnings.push(msg);
}

fn parse_bool(val: &str) -> Option<bool> {
    let lower = val.trim().to_ascii_lowercase();
    match lower.as_str() {
        "true" | "yes" | "1" | "on" => Some(true),
        "false" | "no" | "0" | "off" => Some(false),
        _ => None,
    }
}

fn parse_i64_trunc(val: &str) -> Option<i64> {
    let trimmed = val.trim();
    if let Ok(n) = trimmed.parse::<i64>() {
        return Some(n);
    }
    let f = trimmed.parse::<f64>().ok()?;
    if !f.is_finite() || f < i64::MIN as f64 || f > i64::MAX as f64 {
        return None;
    }
    Some(f.trunc() as i64)
}

fn parse_u32_field(
    val: &str,
    key: &str,
    fallback: u32,
    warnings: &mut Vec<String>,
) -> u32 {
    match val.trim().parse::<i64>() {
        Ok(n) if n >= 0 && n <= u32::MAX as i64 => n as u32,
        _ => {
            push_warn(
                warnings,
                format!("Invalid {key}={val:?} (expected non-negative integer), falling back to {fallback}"),
            );
            fallback
        }
    }
}

fn parse_u32_range(
    val: &str,
    key: &str,
    lo: u32,
    hi: u32,
    fallback: u32,
    allow_float_trunc: bool,
    warnings: &mut Vec<String>,
) -> u32 {
    let parsed = if allow_float_trunc {
        parse_i64_trunc(val)
    } else {
        val.trim().parse::<i64>().ok()
    };

    match parsed {
        Some(n) if n >= lo as i64 && n <= hi as i64 => n as u32,
        Some(n) => {
            push_warn(
                warnings,
                format!("Invalid {key}={n} (expected {lo}..={hi}), falling back to {fallback}"),
            );
            fallback
        }
        None => {
            push_warn(
                warnings,
                format!("Invalid {key}={val:?} (expected integer in {lo}..={hi}), falling back to {fallback}"),
            );
            fallback
        }
    }
}

fn parse_u32_clamped(
    val: &str,
    key: &str,
    lo: i64,
    hi: i64,
    fallback: u32,
    warnings: &mut Vec<String>,
) -> u32 {
    match val.trim().parse::<i64>() {
        Ok(n) if n < lo => {
            push_warn(
                warnings,
                format!("{key}={n} below minimum {lo}, clamping to {lo}"),
            );
            lo.max(0) as u32
        }
        Ok(n) if n > hi => {
            push_warn(
                warnings,
                format!("{key}={n} above maximum {hi}, clamping to {hi}"),
            );
            hi.max(0) as u32
        }
        Ok(n) => n as u32,
        Err(_) => {
            push_warn(
                warnings,
                format!("Invalid {key}={val:?} (expected integer), falling back to {fallback}"),
            );
            fallback
        }
    }
}

fn parse_f64_clamped(
    val: &str,
    key: &str,
    lo: f64,
    hi: f64,
    fallback: f64,
    warnings: &mut Vec<String>,
) -> f64 {
    match val.trim().parse::<f64>() {
        Ok(v) if v.is_finite() => {
            if v < lo {
                push_warn(
                    warnings,
                    format!("{key}={v} below minimum {lo}, clamping to {lo}"),
                );
                lo
            } else if v > hi {
                push_warn(
                    warnings,
                    format!("{key}={v} above maximum {hi}, clamping to {hi}"),
                );
                hi
            } else {
                v
            }
        }
        _ => {
            push_warn(
                warnings,
                format!("Invalid {key}={val:?} (expected number in {lo}..={hi}), falling back to {fallback}"),
            );
            fallback
        }
    }
}

fn parse_theme_color(
    val: &str,
    key: &str,
    target: &mut Color,
    set_flag: Option<&mut bool>,
    warnings: &mut Vec<String>,
) {
    let trimmed = val.trim();
    if trimmed.is_empty() {
        return;
    }
    match Color::parse(trimmed) {
        Ok(color) => {
            *target = color;
            if let Some(flag) = set_flag {
                *flag = true;
            }
        }
        Err(err) => {
            push_warn(warnings, format!("Invalid [Theme] {key}: {err}; keeping default"));
        }
    }
}

fn apply_ini_entry(
    cfg: &mut DockConfig,
    tracker: &mut ParseTracker,
    warnings: &mut Vec<String>,
    line_no: usize,
    section: &str,
    raw_key: &str,
    val: &str,
) {
    let key = raw_key.to_ascii_lowercase();
    match section {
        "dock" => apply_dock_key(cfg, tracker, warnings, &key, val),
        "icons" => apply_icons_key(cfg, warnings, &key, val),
        "margins" => apply_margins_key(cfg, warnings, &key, val),
        "font" => apply_font_key(cfg, warnings, &key, val),
        "theme" => apply_theme_key(cfg, tracker, warnings, &key, val),
        "iconoverrides" => {
            let class_key = raw_key.trim().to_ascii_lowercase();
            if class_key.is_empty() {
                push_warn(
                    warnings,
                    format!("line {line_no}: empty key in [IconOverrides]"),
                );
            } else if val.is_empty() {
                cfg.icon_overrides.remove(&class_key);
            } else {
                cfg.icon_overrides.insert(class_key, val.to_string());
            }
        }
        "" => {
            push_warn(
                warnings,
                format!("line {line_no}: key {raw_key:?} outside any [Section]"),
            );
        }
        other => {
            push_warn(
                warnings,
                format!("line {line_no}: unknown section [{other}] (key {raw_key:?})"),
            );
        }
    }
}

fn apply_dock_key(
    cfg: &mut DockConfig,
    tracker: &mut ParseTracker,
    warnings: &mut Vec<String>,
    key: &str,
    val: &str,
) {
    let lower = val.to_ascii_lowercase();
    match key {
        "position" => match lower.as_str() {
            "bottom" => cfg.position = Position::Bottom,
            "top" => cfg.position = Position::Top,
            "left" => cfg.position = Position::Left,
            "right" => cfg.position = Position::Right,
            _ => {
                push_warn(
                    warnings,
                    format!("Invalid Position={val:?} (expected: bottom, top, left, right), falling back to 'bottom'"),
                );
                cfg.position = Position::Bottom;
            }
        },
        "alignment" => match lower.as_str() {
            "center" => cfg.alignment = Alignment::Center,
            "start" => cfg.alignment = Alignment::Start,
            "end" => cfg.alignment = Alignment::End,
            _ => {
                push_warn(
                    warnings,
                    format!("Invalid Alignment={val:?} (expected: center, start, end), falling back to 'center'"),
                );
                cfg.alignment = Alignment::Center;
            }
        },
        "iconsize" => {
            cfg.icon_size = parse_u32_range(val, "IconSize", 8, 256, 48, true, warnings);
        }
        "layer" => match lower.as_str() {
            "background" => cfg.layer = Layer::Background,
            "bottom" => cfg.layer = Layer::Bottom,
            "top" => cfg.layer = Layer::Top,
            "overlay" => cfg.layer = Layer::Overlay,
            _ => {
                push_warn(
                    warnings,
                    format!("Invalid Layer={val:?} (expected: background, bottom, top, overlay), falling back to 'top'"),
                );
                cfg.layer = Layer::Top;
            }
        },
        "fullwidth" => match parse_bool(val) {
            Some(b) => cfg.full_width = b,
            None => push_warn(
                warnings,
                format!("Invalid FullWidth={val:?} (expected boolean), keeping {}", cfg.full_width),
            ),
        },
        "exclusivezone" => match lower.as_str() {
            "true" | "yes" | "1" | "on" => tracker.ez_state = Some(ExclusiveZoneParse::BoolTrue),
            "false" | "no" | "0" | "off" => tracker.ez_state = Some(ExclusiveZoneParse::Off),
            "auto" => tracker.ez_state = Some(ExclusiveZoneParse::Auto),
            _ => match val.parse::<i64>() {
                Ok(n) if n > 0 && n <= u32::MAX as i64 => {
                    tracker.ez_state = Some(ExclusiveZoneParse::Fixed(n as u32));
                }
                Ok(0) => tracker.ez_state = Some(ExclusiveZoneParse::Off),
                _ => {
                    push_warn(
                        warnings,
                        format!("Invalid ExclusiveZone={val:?}, falling back to off"),
                    );
                    tracker.ez_state = Some(ExclusiveZoneParse::Off);
                }
            },
        },
        "exclusivezonevalue" => {
            if lower == "auto" {
                tracker.ez_value = Some(ExclusiveZoneValueParse::Auto);
            } else {
                match val.parse::<i64>() {
                    Ok(n) if n <= 0 => tracker.ez_value = Some(ExclusiveZoneValueParse::Auto),
                    Ok(n) if n <= u32::MAX as i64 => {
                        tracker.ez_value = Some(ExclusiveZoneValueParse::Fixed(n as u32));
                    }
                    _ => push_warn(
                        warnings,
                        format!("Invalid ExclusiveZoneValue={val:?}, falling back to auto"),
                    ),
                }
            }
        }
        "autohide" => match parse_bool(val) {
            Some(b) => tracker.autohide_legacy = Some(b),
            None => push_warn(
                warnings,
                format!("Invalid AutoHide={val:?} (expected boolean), ignoring"),
            ),
        },
        "autohidemode" => match lower.as_str() {
            "never" => tracker.autohide_mode_explicit = Some(AutoHideMode::Never),
            "always" => tracker.autohide_mode_explicit = Some(AutoHideMode::Always),
            "dodge" => tracker.autohide_mode_explicit = Some(AutoHideMode::Dodge),
            _ => {
                push_warn(
                    warnings,
                    format!("Invalid AutoHideMode={val:?} (expected: never, always, dodge), ignoring"),
                );
            }
        },
        "wm" => match lower.as_str() {
            "auto" => cfg.wm = WmKind::Auto,
            "hyprland" => cfg.wm = WmKind::Hyprland,
            "sway" => cfg.wm = WmKind::Sway,
            "niri" => cfg.wm = WmKind::Niri,
            "mango" => cfg.wm = WmKind::Mango,
            _ => {
                push_warn(
                    warnings,
                    format!("Invalid WM={val:?} (expected: auto, hyprland, sway, niri, mango), falling back to 'auto'"),
                );
                cfg.wm = WmKind::Auto;
            }
        },
        "curve" => match lower.as_str() {
            "gaussian" => cfg.curve = MagnificationCurve::Gaussian,
            "cosine" => cfg.curve = MagnificationCurve::Cosine,
            "cubic" => cfg.curve = MagnificationCurve::Cubic,
            "linear" => cfg.curve = MagnificationCurve::Linear,
            _ => {
                push_warn(
                    warnings,
                    format!("Invalid Curve={val:?} (expected: gaussian, cosine, cubic, linear), falling back to 'gaussian'"),
                );
                cfg.curve = MagnificationCurve::Gaussian;
            }
        },
        "launchercmd" => cfg.launcher_cmd = val.to_string(),
        "launcherpos" => match lower.as_str() {
            "start" => cfg.launcher_pos = LauncherPos::Start,
            "end" => cfg.launcher_pos = LauncherPos::End,
            "none" => cfg.launcher_pos = LauncherPos::None,
            _ => {
                push_warn(
                    warnings,
                    format!("Invalid LauncherPos={val:?} (expected: start, end, none), falling back to 'start'"),
                );
                cfg.launcher_pos = LauncherPos::Start;
            }
        },
        "launchericon" => cfg.launcher_icon = val.to_string(),
        "launchericonsize" => {
            cfg.launcher_icon_size = parse_u32_field(val, "LauncherIconSize", 0, warnings);
        }
        "launcherhoverbg" => match parse_bool(val) {
            Some(b) => cfg.launcher_hover_bg = b,
            None => push_warn(
                warnings,
                format!("Invalid LauncherHoverBg={val:?} (expected boolean), keeping {}", cfg.launcher_hover_bg),
            ),
        },
        "launcherhoverbgsize" => {
            cfg.launcher_hover_bg_size =
                parse_u32_field(val, "LauncherHoverBgSize", 0, warnings);
        }
        "iconhoverbg" => match parse_bool(val) {
            Some(b) => cfg.icon_hover_bg = b,
            None => push_warn(
                warnings,
                format!("Invalid IconHoverBg={val:?} (expected boolean), keeping {}", cfg.icon_hover_bg),
            ),
        },
        "workspacecount" => {
            cfg.workspace_count =
                parse_u32_range(val, "WorkspaceCount", 1, 20, 5, false, warnings);
        }
        "hotspotdelay" => {
            cfg.hotspot_delay =
                parse_u32_range(val, "HotspotDelay", 0, 5000, 300, false, warnings);
        }
        "mode" => match lower.as_str() {
            "static" => cfg.mode = DockMode::Static,
            "snappy" => cfg.mode = DockMode::Snappy,
            _ => {
                push_warn(
                    warnings,
                    format!("Invalid Mode={val:?} (expected: static, snappy), falling back to 'static'"),
                );
                cfg.mode = DockMode::Static;
            }
        },
        "spread" => {
            cfg.spread = parse_u32_clamped(val, "Spread", 1, 6, 3, warnings);
        }
        "iconspacing" => {
            cfg.icon_spacing = parse_u32_clamped(val, "IconSpacing", 0, i64::MAX, 2, warnings);
        }
        "magnification" => {
            cfg.magnification = parse_f64_clamped(val, "Magnification", 0.0, 2.0, 0.78, warnings);
        }
        "risespacing" => {
            cfg.rise_spacing = parse_f64_clamped(val, "RiseSpacing", 0.0, 2.0, 0.5, warnings);
        }
        "contractdelay" | "restoredelay" => {
            cfg.contract_delay = parse_u32_clamped(val, "ContractDelay", 0, 2000, 0, warnings);
        }
        _ => push_warn(warnings, format!("Unknown key in [Dock]: {key}")),
    }
}

fn apply_icons_key(
    cfg: &mut DockConfig,
    warnings: &mut Vec<String>,
    key: &str,
    val: &str,
) {
    match key {
        "iconsize" => {
            cfg.icon_size = parse_u32_range(val, "IconSize", 8, 256, 48, true, warnings);
        }
        "theme" | "icontheme" => {
            if val.eq_ignore_ascii_case("default") {
                cfg.icon_theme.clear();
            } else {
                cfg.icon_theme = val.to_string();
            }
        }
        "fallback" | "fallbackicon" => {
            if val.is_empty() || val.eq_ignore_ascii_case("default") {
                cfg.icon_fallback = "application-x-executable".to_string();
            } else {
                cfg.icon_fallback = val.to_string();
            }
        }
        _ => push_warn(warnings, format!("Unknown key in [Icons]: {key}")),
    }
}

fn apply_margins_key(
    cfg: &mut DockConfig,
    warnings: &mut Vec<String>,
    key: &str,
    val: &str,
) {
    match key {
        "top" => cfg.margins.top = parse_u32_field(val, "Margins.Top", 0, warnings),
        "bottom" => cfg.margins.bottom = parse_u32_field(val, "Margins.Bottom", 5, warnings),
        "left" => cfg.margins.left = parse_u32_field(val, "Margins.Left", 0, warnings),
        "right" => cfg.margins.right = parse_u32_field(val, "Margins.Right", 0, warnings),
        _ => push_warn(warnings, format!("Unknown key in [Margins]: {key}")),
    }
}

fn apply_font_key(
    cfg: &mut DockConfig,
    warnings: &mut Vec<String>,
    key: &str,
    val: &str,
) {
    match key {
        "family" => {
            if !val.is_empty() {
                cfg.font_family = val.to_string();
            }
        }
        "weight" => match val.to_ascii_lowercase().as_str() {
            "light" => cfg.font_weight = FontWeight::Light,
            "normal" | "regular" => cfg.font_weight = FontWeight::Normal,
            "medium" => cfg.font_weight = FontWeight::Medium,
            "semibold" | "demibold" => cfg.font_weight = FontWeight::SemiBold,
            "bold" => cfg.font_weight = FontWeight::Bold,
            _ => {
                push_warn(
                    warnings,
                    format!("Invalid Font.Weight={val:?} (expected: Light, Normal, Medium, SemiBold, Bold), keeping {:?}", cfg.font_weight),
                );
            }
        },
        _ => push_warn(warnings, format!("Unknown key in [Font]: {key}")),
    }
}

fn apply_theme_key(
    cfg: &mut DockConfig,
    tracker: &mut ParseTracker,
    warnings: &mut Vec<String>,
    key: &str,
    val: &str,
) {
    match key {
        "background" | "bgcolor" | "dockbg" => parse_theme_color(
            val,
            "Background",
            &mut cfg.theme.bg,
            Some(&mut tracker.set_bg),
            warnings,
        ),
        "bordercolor" | "dockoutline" | "outlinecolor" => parse_theme_color(
            val,
            "BorderColor",
            &mut cfg.theme.border_color,
            Some(&mut tracker.set_border),
            warnings,
        ),
        "borderwidth" | "outlineborderwidth" => {
            cfg.theme.border_width = parse_u32_field(val, "Theme.BorderWidth", 1, warnings);
        }
        "radius" | "dockradius" => {
            cfg.theme.radius = parse_u32_field(val, "Theme.Radius", 16, warnings);
        }
        "dotrunning" => parse_theme_color(
            val,
            "DotRunning",
            &mut cfg.theme.dot_running,
            None,
            warnings,
        ),
        "dotactive" => parse_theme_color(
            val,
            "DotActive",
            &mut cfg.theme.dot_active,
            None,
            warnings,
        ),
        "accentcolor" | "accent" => parse_theme_color(
            val,
            "AccentColor",
            &mut cfg.theme.accent,
            Some(&mut tracker.set_accent),
            warnings,
        ),
        "textcolor" => parse_theme_color(
            val,
            "TextColor",
            &mut cfg.theme.text_color,
            Some(&mut tracker.set_text_color),
            warnings,
        ),
        "iconhoverbg" => parse_theme_color(
            val,
            "IconHoverBg",
            &mut cfg.theme.icon_hover_bg,
            Some(&mut tracker.set_icon_hover_bg),
            warnings,
        ),
        "launcherhoverbg" => parse_theme_color(
            val,
            "LauncherHoverBg",
            &mut cfg.theme.launcher_hover_bg,
            None,
            warnings,
        ),
        "menubg" | "menubackground" => parse_theme_color(
            val,
            "MenuBg",
            &mut cfg.theme.menu_bg,
            Some(&mut tracker.set_menu_bg),
            warnings,
        ),
        "menuborder" | "menubordercolor" => parse_theme_color(
            val,
            "MenuBorder",
            &mut cfg.theme.menu_border,
            Some(&mut tracker.set_menu_border),
            warnings,
        ),
        "menuhoverbg" | "menuhover" => parse_theme_color(
            val,
            "MenuHoverBg",
            &mut cfg.theme.menu_hover_bg,
            Some(&mut tracker.set_menu_hover_bg),
            warnings,
        ),
        "menutextcolor" | "menutext" => parse_theme_color(
            val,
            "MenuTextColor",
            &mut cfg.theme.menu_text_color,
            Some(&mut tracker.set_menu_text_color),
            warnings,
        ),
        "menuaccent" | "menuactivebar" => parse_theme_color(
            val,
            "MenuAccent",
            &mut cfg.theme.menu_accent,
            Some(&mut tracker.set_menu_accent),
            warnings,
        ),
        "menuseparator" | "menuseparatorcolor" => parse_theme_color(
            val,
            "MenuSeparator",
            &mut cfg.theme.menu_separator,
            Some(&mut tracker.set_menu_separator),
            warnings,
        ),
        _ => push_warn(warnings, format!("Unknown key in [Theme]: {key}")),
    }
}

fn finalize_config(
    cfg: &mut DockConfig,
    tracker: &ParseTracker,
    _warnings: &mut Vec<String>,
) {
    // AutoHideMode resolution: explicit AutoHideMode wins over legacy AutoHide.
    cfg.autohide_mode = match tracker.autohide_mode_explicit {
        Some(mode) => mode,
        None => match tracker.autohide_legacy {
            Some(true) => AutoHideMode::Always,
            Some(false) | None => AutoHideMode::Never,
        },
    };

    // ExclusiveZone + ExclusiveZoneValue resolution (order-independent).
    cfg.exclusive_zone = match tracker.ez_state {
        None | Some(ExclusiveZoneParse::Off) => ExclusiveZone::Off,
        Some(ExclusiveZoneParse::Fixed(px)) => ExclusiveZone::Fixed(px),
        Some(ExclusiveZoneParse::BoolTrue) | Some(ExclusiveZoneParse::Auto) => {
            match tracker.ez_value {
                Some(ExclusiveZoneValueParse::Fixed(px)) => ExclusiveZone::Fixed(px),
                Some(ExclusiveZoneValueParse::Auto) | None => ExclusiveZone::Auto,
            }
        }
    };

    // Theme menu fallback cascade (mirrors DaemonBridge.qml).
    if !tracker.set_menu_bg && tracker.set_bg {
        cfg.theme.menu_bg = cfg.theme.bg;
    }
    if !tracker.set_menu_border && tracker.set_border {
        cfg.theme.menu_border = cfg.theme.border_color;
    }
    if !tracker.set_menu_hover_bg && tracker.set_icon_hover_bg {
        cfg.theme.menu_hover_bg = cfg.theme.icon_hover_bg;
    }
    if !tracker.set_menu_text_color && tracker.set_text_color {
        cfg.theme.menu_text_color = cfg.theme.text_color;
    }
    if !tracker.set_menu_accent && tracker.set_accent {
        cfg.theme.menu_accent = cfg.theme.accent;
    }
    if !tracker.set_menu_separator && tracker.set_border {
        cfg.theme.menu_separator = cfg.theme.border_color;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_legacy_expectations() {
        let cfg = DockConfig::default();
        assert_eq!(cfg.position, Position::Bottom);
        assert_eq!(cfg.alignment, Alignment::Center);
        assert_eq!(cfg.icon_size, 48);
        assert_eq!(cfg.icon_theme, "");
        assert_eq!(cfg.icon_fallback, "application-x-executable");
        assert_eq!(cfg.layer, Layer::Overlay);
        assert!(!cfg.full_width);
        assert_eq!(cfg.exclusive_zone, ExclusiveZone::Off);
        assert_eq!(cfg.margins.bottom, 5);
        assert_eq!(cfg.autohide_mode, AutoHideMode::Never);
        assert_eq!(cfg.wm, WmKind::Auto);
        assert_eq!(cfg.curve, MagnificationCurve::Gaussian);
        assert_eq!(cfg.launcher_cmd, "fuzzel");
        assert_eq!(cfg.launcher_pos, LauncherPos::Start);
        assert_eq!(cfg.launcher_icon, "dots");
        assert_eq!(cfg.launcher_icon_size, 0);
        assert!(cfg.launcher_hover_bg);
        assert_eq!(cfg.launcher_hover_bg_size, 0);
        assert!(cfg.icon_hover_bg);
        assert_eq!(cfg.font_family, "Sans");
        assert_eq!(cfg.font_weight, FontWeight::Bold);
        assert_eq!(cfg.workspace_count, 5);
        assert_eq!(cfg.hotspot_delay, 300);
        assert_eq!(cfg.mode, DockMode::Static);
        assert_eq!(cfg.spread, 3);
        assert_eq!(cfg.icon_spacing, 2);
        assert!((cfg.magnification - 0.78).abs() < 1e-9);
        assert!((cfg.rise_spacing - 0.5).abs() < 1e-9);
        assert_eq!(cfg.contract_delay, 0);
    }

    #[test]
    fn case_insensitive_sections_keys_and_enums() {
        let ini = r#"
            [dOcK]
            position = TOP
            alignment = End
            mode = SnApPy
            layer = BACKGROUND
            launcherpos = NONE
            wm = Hyprland
            curve = COSINE
            fullwidth = yes
            autohide = 1

            [iCoNs]
            iconsize = 64
            icontheme = default
            fallbackicon = default

            [fOnT]
            family = JetBrainsMono Nerd Font
            weight = SemiBold
        "#;

        let res = DockConfig::parse_ini_str(ini);
        assert!(res.warnings.is_empty(), "unexpected warnings: {:?}", res.warnings);
        let c = res.config;
        assert_eq!(c.position, Position::Top);
        assert_eq!(c.alignment, Alignment::End);
        assert_eq!(c.mode, DockMode::Snappy);
        assert_eq!(c.layer, Layer::Background);
        assert_eq!(c.launcher_pos, LauncherPos::None);
        assert_eq!(c.wm, WmKind::Hyprland);
        assert_eq!(c.curve, MagnificationCurve::Cosine);
        assert!(c.full_width);
        assert_eq!(c.autohide_mode, AutoHideMode::Always);
        assert_eq!(c.icon_size, 64);
        assert_eq!(c.icon_theme, "");
        assert_eq!(c.icon_fallback, "application-x-executable");
        assert_eq!(c.font_family, "JetBrainsMono Nerd Font");
        assert_eq!(c.font_weight, FontWeight::SemiBold);
    }

    #[test]
    fn autohide_mode_precedence() {
        let res = DockConfig::parse_ini_str("[Dock]\nAutoHide=true\nAutoHideMode=dodge\n");
        assert!(res.warnings.is_empty());
        assert_eq!(res.config.autohide_mode, AutoHideMode::Dodge);

        let res2 = DockConfig::parse_ini_str("[Dock]\nAutoHideMode=never\nAutoHide=true\n");
        assert!(res2.warnings.is_empty());
        assert_eq!(res2.config.autohide_mode, AutoHideMode::Never);

        let res3 = DockConfig::parse_ini_str("[Dock]\nAutoHide=true\nAutoHideMode=bogus\n");
        assert_eq!(res3.warnings.len(), 1);
        assert_eq!(res3.config.autohide_mode, AutoHideMode::Always);
    }

    #[test]
    fn exclusive_zone_combinations_are_order_independent() {
        assert_eq!(
            DockConfig::parse_ini_str("[Dock]\nExclusiveZone=true\nExclusiveZoneValue=48\n")
                .config
                .exclusive_zone,
            ExclusiveZone::Fixed(48)
        );
        assert_eq!(
            DockConfig::parse_ini_str("[Dock]\nExclusiveZoneValue=48\nExclusiveZone=true\n")
                .config
                .exclusive_zone,
            ExclusiveZone::Fixed(48)
        );
        assert_eq!(
            DockConfig::parse_ini_str("[Dock]\nExclusiveZone=false\nExclusiveZoneValue=48\n")
                .config
                .exclusive_zone,
            ExclusiveZone::Off
        );
        assert_eq!(
            DockConfig::parse_ini_str("[Dock]\nExclusiveZone=auto\n")
                .config
                .exclusive_zone,
            ExclusiveZone::Auto
        );
        assert_eq!(
            DockConfig::parse_ini_str("[Dock]\nExclusiveZone=52\n")
                .config
                .exclusive_zone,
            ExclusiveZone::Fixed(52)
        );
    }

    #[test]
    fn invalid_values_warn_and_fallback() {
        let ini = r#"
            [Dock]
            Position=diagonal
            Mode=turboboost
            Layer=celestial
            WM=x11
            Curve=exponential
            IconSize=500
            WorkspaceCount=0
            HotspotDelay=9999
            Spread=12
            IconSpacing=-4
            Magnification=9.0
            RiseSpacing=-1.0
            ContractDelay=5000
            [Theme]
            Background=not-a-color
        "#;
        let res = DockConfig::parse_ini_str(ini);
        assert_eq!(res.warnings.len(), 14, "warnings: {:?}", res.warnings);
        let c = res.config;
        assert_eq!(c.position, Position::Bottom);
        assert_eq!(c.mode, DockMode::Static);
        assert_eq!(c.layer, Layer::Top);
        assert_eq!(c.wm, WmKind::Auto);
        assert_eq!(c.curve, MagnificationCurve::Gaussian);
        assert_eq!(c.icon_size, 48);
        assert_eq!(c.workspace_count, 5);
        assert_eq!(c.hotspot_delay, 300);
        assert_eq!(c.spread, 6);
        assert_eq!(c.icon_spacing, 0);
        assert!((c.magnification - 2.0).abs() < 1e-9);
        assert!((c.rise_spacing - 0.0).abs() < 1e-9);
        assert_eq!(c.contract_delay, 2000);
        assert_eq!(c.theme.bg, ThemeConfig::default().bg);
    }

    #[test]
    fn theme_cascade_and_icon_overrides() {
        let ini = r#"
            [Theme]
            Background=#112233CC
            BorderColor=#FFFFFF20
            IconHoverBg=rgba(255, 255, 255, 0.2)
            TextColor=#EEEEEE
            AccentColor=#FF00AA

            [IconOverrides]
            Firefox = firefox-nightly
            Sauerbraten = /tmp/cube.png
        "#;
        let res = DockConfig::parse_ini_str(ini);
        assert!(res.warnings.is_empty());
        let c = res.config;
        assert_eq!(c.theme.menu_bg, Color::from_rgba(0x11, 0x22, 0x33, 0xcc));
        assert_eq!(
            c.theme.menu_border,
            Color::from_rgba(0xff, 0xff, 0xff, 0x20)
        );
        assert_eq!(
            c.theme.menu_separator,
            Color::from_rgba(0xff, 0xff, 0xff, 0x20)
        );
        assert_eq!(c.theme.menu_hover_bg, Color::from_rgba(255, 255, 255, 51));
        assert_eq!(c.theme.menu_text_color, Color::from_rgb(0xee, 0xee, 0xee));
        assert_eq!(c.theme.menu_accent, Color::from_rgb(0xff, 0x00, 0xaa));
        assert_eq!(c.get_icon_override("firefox"), Some("firefox-nightly"));
        assert_eq!(c.get_icon_override("SAUERBRATEN"), Some("/tmp/cube.png"));
    }

    #[test]
    fn resolve_config_path_prefers_xdg() {
        let p = resolve_config_path(Some(OsStr::new("/xdg")), Some(OsStr::new("/home/u")));
        assert_eq!(p, Some(PathBuf::from("/xdg/snappy-dock/config.ini")));
        let p2 = resolve_config_path(Some(OsStr::new("")), Some(OsStr::new("/home/u")));
        assert_eq!(
            p2,
            Some(PathBuf::from("/home/u/.config/snappy-dock/config.ini"))
        );
        assert_eq!(resolve_config_path(None, None), None);
    }

    #[test]
    fn parses_legacy_config_ini_example_cleanly() {
        let example_path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../snappy-dock(old)/config/config.ini.example");
        assert!(
            example_path.exists(),
            "missing example config at {}",
            example_path.display()
        );
        let res = DockConfig::load_from_path(&example_path);
        assert!(
            res.warnings.is_empty(),
            "unexpected warnings parsing config.ini.example: {:?}",
            res.warnings
        );
        assert_eq!(res.config.mode, DockMode::Snappy);
        assert_eq!(res.config.autohide_mode, AutoHideMode::Always);
        assert_eq!(res.config.icon_size, 32);
        assert_eq!(res.config.icon_theme, "Tela-dracula");
        assert_eq!(res.config.font_family, "Rubik");
        assert_eq!(res.config.hotspot_delay, 800);
        assert_eq!(res.config.spread, 2);
        assert_eq!(res.config.icon_spacing, 3);
        assert!((res.config.magnification - 1.0).abs() < 1e-9);
        assert!((res.config.rise_spacing - 1.0).abs() < 1e-9);
    }

    #[test]
    fn to_ini_string_and_atomic_save_roundtrip_cleanly() {
        let def = DockConfig::default();
        let def_res = DockConfig::parse_ini_str(&def.to_ini_string());
        assert!(def_res.warnings.is_empty(), "warnings: {:?}", def_res.warnings);
        assert_eq!(def_res.config, def);

        let mut custom = DockConfig {
            wm: WmKind::Hyprland,
            position: Position::Left,
            alignment: Alignment::End,
            layer: Layer::Top,
            full_width: true,
            exclusive_zone: ExclusiveZone::Fixed(52),
            autohide_mode: AutoHideMode::Dodge,
            hotspot_delay: 450,
            launcher_cmd: "rofi -show drun".to_string(),
            launcher_pos: LauncherPos::End,
            launcher_icon: "󱄅".to_string(),
            launcher_icon_size: 24,
            launcher_hover_bg: false,
            launcher_hover_bg_size: 38,
            icon_hover_bg: false,
            workspace_count: 9,
            mode: DockMode::Snappy,
            curve: MagnificationCurve::Cubic,
            magnification: 1.25,
            spread: 4,
            icon_spacing: 6,
            rise_spacing: 0.85,
            contract_delay: 150,
            icon_size: 56,
            icon_theme: "Tela-dracula".to_string(),
            icon_fallback: "custom-fallback".to_string(),
            margins: Margins {
                top: 4,
                bottom: 8,
                left: 10,
                right: 2,
            },
            font_family: "Inter".to_string(),
            font_weight: FontWeight::SemiBold,
            ..Default::default()
        };
        custom.theme.bg = Color::from_rgba(0x11, 0x22, 0x33, 0xdd);
        custom.theme.border_width = 2;
        custom.theme.radius = 20;
        custom.theme.menu_accent = Color::from_rgb(0x99, 0xaa, 0xbb);
        custom
            .icon_overrides
            .insert("firefox".to_string(), "firefox-nightly".to_string());

        let ini = custom.to_ini_string();
        let res = DockConfig::parse_ini_str(&ini);
        assert!(res.warnings.is_empty(), "warnings: {:?}", res.warnings);
        assert_eq!(res.config, custom);

        let dir = std::env::temp_dir().join(format!("snappy_core_save_{}", std::process::id()));
        let cfg_path = dir.join("config.ini");
        custom.save_to_path(&cfg_path).expect("save_to_path");
        let loaded = DockConfig::load_from_path(&cfg_path);
        assert!(loaded.warnings.is_empty());
        assert_eq!(loaded.config, custom);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_user_config_ini_if_present() {
        let Some(path) = default_config_path() else {
            return;
        };
        if !path.exists() {
            return;
        }
        let res = DockConfig::load_from_path(&path);
        assert!(
            res.warnings.is_empty(),
            "unexpected warnings parsing {}: {:?}",
            path.display(),
            res.warnings
        );
    }
}
