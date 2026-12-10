//! INI configuration parser, validator, and XDG path resolution.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::color::Color;

use super::types::{
    Alignment, AutoHideMode, ConfigLoadResult, DockConfig, DockMode, ExclusiveZone, FontWeight,
    LauncherPos, Layer, MagnificationCurve, Position, WmKind,
};

impl DockConfig {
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
                    format!(
                        "Failed to read config {}: {err}; using defaults",
                        path.display()
                    ),
                );
                ConfigLoadResult {
                    config: DockConfig::default(),
                    warnings,
                }
            }
        }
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
    home.filter(|v| !v.is_empty()).map(|h| {
        PathBuf::from(h)
            .join(".config")
            .join("snappy-dock")
            .join("config.ini")
    })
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

fn parse_u32_field(val: &str, key: &str, fallback: u32, warnings: &mut Vec<String>) -> u32 {
    match val.trim().parse::<i64>() {
        Ok(n) if n >= 0 && n <= u32::MAX as i64 => n as u32,
        _ => {
            push_warn(
                warnings,
                format!(
                    "Invalid {key}={val:?} (expected non-negative integer), falling back to {fallback}"
                ),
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
                format!(
                    "Invalid {key}={val:?} (expected integer in {lo}..={hi}), falling back to {fallback}"
                ),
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
                format!(
                    "Invalid {key}={val:?} (expected number in {lo}..={hi}), falling back to {fallback}"
                ),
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
            push_warn(
                warnings,
                format!("Invalid [Theme] {key}: {err}; keeping default"),
            );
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
                    format!(
                        "Invalid Position={val:?} (expected: bottom, top, left, right), falling back to 'bottom'"
                    ),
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
                    format!(
                        "Invalid Alignment={val:?} (expected: center, start, end), falling back to 'center'"
                    ),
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
                    format!(
                        "Invalid Layer={val:?} (expected: background, bottom, top, overlay), falling back to 'top'"
                    ),
                );
                cfg.layer = Layer::Top;
            }
        },
        "fullwidth" => match parse_bool(val) {
            Some(b) => cfg.full_width = b,
            None => push_warn(
                warnings,
                format!(
                    "Invalid FullWidth={val:?} (expected boolean), keeping {}",
                    cfg.full_width
                ),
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
                    format!(
                        "Invalid AutoHideMode={val:?} (expected: never, always, dodge), ignoring"
                    ),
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
                    format!(
                        "Invalid WM={val:?} (expected: auto, hyprland, sway, niri, mango), falling back to 'auto'"
                    ),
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
                    format!(
                        "Invalid Curve={val:?} (expected: gaussian, cosine, cubic, linear), falling back to 'gaussian'"
                    ),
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
                    format!(
                        "Invalid LauncherPos={val:?} (expected: start, end, none), falling back to 'start'"
                    ),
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
                format!(
                    "Invalid LauncherHoverBg={val:?} (expected boolean), keeping {}",
                    cfg.launcher_hover_bg
                ),
            ),
        },
        "launcherhoverbgsize" => {
            cfg.launcher_hover_bg_size = parse_u32_field(val, "LauncherHoverBgSize", 0, warnings);
        }
        "iconhoverbg" => match parse_bool(val) {
            Some(b) => cfg.icon_hover_bg = b,
            None => push_warn(
                warnings,
                format!(
                    "Invalid IconHoverBg={val:?} (expected boolean), keeping {}",
                    cfg.icon_hover_bg
                ),
            ),
        },
        "workspacecount" => {
            cfg.workspace_count = parse_u32_range(val, "WorkspaceCount", 1, 20, 5, false, warnings);
        }
        "hotspotdelay" => {
            cfg.hotspot_delay = parse_u32_range(val, "HotspotDelay", 0, 5000, 300, false, warnings);
        }
        "mode" => match lower.as_str() {
            "static" => cfg.mode = DockMode::Static,
            "snappy" => cfg.mode = DockMode::Snappy,
            _ => {
                push_warn(
                    warnings,
                    format!(
                        "Invalid Mode={val:?} (expected: static, snappy), falling back to 'static'"
                    ),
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
            tracing::debug!("Ignoring deprecated key '{key}' in [Dock]");
        }
        _ => push_warn(warnings, format!("Unknown key in [Dock]: {key}")),
    }
}

fn apply_icons_key(cfg: &mut DockConfig, warnings: &mut Vec<String>, key: &str, val: &str) {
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

fn apply_margins_key(cfg: &mut DockConfig, warnings: &mut Vec<String>, key: &str, val: &str) {
    match key {
        "top" => cfg.margins.top = parse_u32_field(val, "Margins.Top", 0, warnings),
        "bottom" => cfg.margins.bottom = parse_u32_field(val, "Margins.Bottom", 5, warnings),
        "left" => cfg.margins.left = parse_u32_field(val, "Margins.Left", 0, warnings),
        "right" => cfg.margins.right = parse_u32_field(val, "Margins.Right", 0, warnings),
        _ => push_warn(warnings, format!("Unknown key in [Margins]: {key}")),
    }
}

fn apply_font_key(cfg: &mut DockConfig, warnings: &mut Vec<String>, key: &str, val: &str) {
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
                    format!(
                        "Invalid Font.Weight={val:?} (expected: Light, Normal, Medium, SemiBold, Bold), keeping {:?}",
                        cfg.font_weight
                    ),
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
        "dotactive" => {
            parse_theme_color(val, "DotActive", &mut cfg.theme.dot_active, None, warnings)
        }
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

fn finalize_config(cfg: &mut DockConfig, tracker: &ParseTracker, _warnings: &mut Vec<String>) {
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

    // Theme menu fallback cascade: menu colors inherit from matching dock colors when omitted.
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
