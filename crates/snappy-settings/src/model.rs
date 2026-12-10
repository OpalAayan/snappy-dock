//! Pure-Rust headless state, configuration fields, validation, and dock IPC model.
//!
//! Kept strictly free of GTK imports so all business logic, numeric bounds,
//! preset roundtrips, and pinned list operations run cleanly under `cargo test`.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use snappy_core::color::Color;
use snappy_core::config::{DockConfig, ExclusiveZone, ThemeConfig, default_config_path};
use snappy_core::ipc::{ControlCommand, send_control_command};
use snappy_core::state::{DockState, PinnedEntry, default_pinned_path};
use snappy_icons::{DesktopAppInfo, list_installed_apps, list_installed_icon_themes};

pub const MAX_VISIBLE_SEARCH_APPS: usize = 24;

/// Top-level navigation pages in the sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Page {
    Layout,
    Snappy,
    Appearance,
    Launcher,
    Pinned,
}

impl Page {
    /// Ordered list of all sidebar navigation pages.
    pub const ALL: &'static [Self] = &[
        Self::Layout,
        Self::Snappy,
        Self::Appearance,
        Self::Launcher,
        Self::Pinned,
    ];

    /// Unique `gtk::Stack` child identifier.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Layout => "layout",
            Self::Snappy => "snappy",
            Self::Appearance => "appearance",
            Self::Launcher => "launcher",
            Self::Pinned => "pinned",
        }
    }

    /// Sidebar and header title for this page.
    pub const fn title(self) -> &'static str {
        match self {
            Self::Layout => "Layout & Visibility",
            Self::Snappy => "Snappy & Motion",
            Self::Appearance => "Appearance & Theme",
            Self::Launcher => "Launcher & System",
            Self::Pinned => "Pinned Apps",
        }
    }

    /// Short muted subtitle displayed beneath the header title.
    pub const fn subtitle(self) -> &'static str {
        match self {
            Self::Layout => "Screen placement, auto-hide behavior, exclusive zone, and margins",
            Self::Snappy => "Magnification wave curve, hover physics, and neighbor spacing",
            Self::Appearance => "Theme presets, icons, typography, and custom dock/menu colors",
            Self::Launcher => {
                "App launcher button, hover highlights, workspaces, and compositor IPC"
            }
            Self::Pinned => "Manage pinned order, add installed apps, and set icon overrides",
        }
    }

    /// Keyboard shortcut hint shown subtly in the sidebar (`Alt+1`..`Alt+5`).
    pub const fn shortcut(self) -> &'static str {
        match self {
            Self::Layout => "Alt+1",
            Self::Snappy => "Alt+2",
            Self::Appearance => "Alt+3",
            Self::Launcher => "Alt+4",
            Self::Pinned => "Alt+5",
        }
    }
}

/// Live connection state of the `snappy-dock` process over `snappy-dock.sock`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DockStatus {
    Running(String),
    NotRunning,
    Error(String),
}

/// Exclusive zone UI selector variants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExclusiveZoneKind {
    Off,
    Auto,
    Fixed,
}

/// RGBA color channels for inline color sliders.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorChannel {
    R,
    G,
    B,
    A,
}

/// Identifiers for every `[Theme]` color entry editable on the Appearance page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ColorField {
    Bg,
    BorderColor,
    DotActive,
    DotRunning,
    Accent,
    TextColor,
    IconHoverBg,
    LauncherHoverBg,
    MenuBg,
    MenuBorder,
    MenuHoverBg,
    MenuTextColor,
    MenuAccent,
    MenuSeparator,
}

impl ColorField {
    /// Dock pill & indicator colors.
    pub const DOCK_FIELDS: &'static [Self] = &[
        Self::Bg,
        Self::BorderColor,
        Self::DotActive,
        Self::DotRunning,
        Self::Accent,
        Self::TextColor,
        Self::IconHoverBg,
        Self::LauncherHoverBg,
    ];

    /// Context menu & tooltip colors.
    pub const MENU_FIELDS: &'static [Self] = &[
        Self::MenuBg,
        Self::MenuBorder,
        Self::MenuHoverBg,
        Self::MenuTextColor,
        Self::MenuAccent,
        Self::MenuSeparator,
    ];

    /// All 14 theme color fields.
    pub const ALL: &'static [Self] = &[
        Self::Bg,
        Self::BorderColor,
        Self::DotActive,
        Self::DotRunning,
        Self::Accent,
        Self::TextColor,
        Self::IconHoverBg,
        Self::LauncherHoverBg,
        Self::MenuBg,
        Self::MenuBorder,
        Self::MenuHoverBg,
        Self::MenuTextColor,
        Self::MenuAccent,
        Self::MenuSeparator,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Bg => "Dock Background",
            Self::BorderColor => "Dock Border",
            Self::DotActive => "Active Dot",
            Self::DotRunning => "Running Dot",
            Self::Accent => "Accent Color",
            Self::TextColor => "Text Color",
            Self::IconHoverBg => "Icon Hover Pill",
            Self::LauncherHoverBg => "Launcher Hover Pill",
            Self::MenuBg => "Menu Background",
            Self::MenuBorder => "Menu Border",
            Self::MenuHoverBg => "Menu Row Hover",
            Self::MenuTextColor => "Menu Text",
            Self::MenuAccent => "Menu Accent Bar",
            Self::MenuSeparator => "Menu Separator",
        }
    }

    pub const fn subtitle(self) -> &'static str {
        match self {
            Self::Bg => "Background fill of the dock pill bar",
            Self::BorderColor => "1px–6px outline around the dock pill",
            Self::DotActive => "Indicator pill beneath focused apps",
            Self::DotRunning => "Indicator dot for background windows",
            Self::Accent => "Primary highlight tint",
            Self::TextColor => "Custom launcher glyph & badge tint",
            Self::IconHoverBg => "Highlight behind hovered dock icons",
            Self::LauncherHoverBg => "Highlight behind hovered launcher button",
            Self::MenuBg => "Right-click context menu & tooltip fill",
            Self::MenuBorder => "Popup card border color",
            Self::MenuHoverBg => "Hovered row highlight inside menus",
            Self::MenuTextColor => "Menu and tooltip text color",
            Self::MenuAccent => "Active item bar and submenu chevron tint",
            Self::MenuSeparator => "Hairline divider inside context menus",
        }
    }

    pub const fn get(self, theme: &ThemeConfig) -> Color {
        match self {
            Self::Bg => theme.bg,
            Self::BorderColor => theme.border_color,
            Self::DotActive => theme.dot_active,
            Self::DotRunning => theme.dot_running,
            Self::Accent => theme.accent,
            Self::TextColor => theme.text_color,
            Self::IconHoverBg => theme.icon_hover_bg,
            Self::LauncherHoverBg => theme.launcher_hover_bg,
            Self::MenuBg => theme.menu_bg,
            Self::MenuBorder => theme.menu_border,
            Self::MenuHoverBg => theme.menu_hover_bg,
            Self::MenuTextColor => theme.menu_text_color,
            Self::MenuAccent => theme.menu_accent,
            Self::MenuSeparator => theme.menu_separator,
        }
    }

    pub fn set(self, theme: &mut ThemeConfig, color: Color) {
        match self {
            Self::Bg => theme.bg = color,
            Self::BorderColor => theme.border_color = color,
            Self::DotActive => theme.dot_active = color,
            Self::DotRunning => theme.dot_running = color,
            Self::Accent => theme.accent = color,
            Self::TextColor => theme.text_color = color,
            Self::IconHoverBg => theme.icon_hover_bg = color,
            Self::LauncherHoverBg => theme.launcher_hover_bg = color,
            Self::MenuBg => theme.menu_bg = color,
            Self::MenuBorder => theme.menu_border = color,
            Self::MenuHoverBg => theme.menu_hover_bg = color,
            Self::MenuTextColor => theme.menu_text_color = color,
            Self::MenuAccent => theme.menu_accent = color,
            Self::MenuSeparator => theme.menu_separator = color,
        }
    }
}

/// Identifiers for every numeric setting paired with an inline editable pill input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NumericField {
    HotspotDelay,
    ExclusiveZonePx,
    MarginBottom,
    MarginTop,
    MarginLeft,
    MarginRight,
    Magnification,
    Spread,
    RiseSpacing,
    IconSpacing,
    IconSize,
    BorderWidth,
    Radius,
    LauncherIconSize,
    LauncherHoverBgSize,
    WorkspaceCount,
}

impl NumericField {
    /// Unit suffix rendered next to the inline numeric pill input.
    pub const fn unit(self) -> &'static str {
        match self {
            Self::HotspotDelay => "ms",
            Self::ExclusiveZonePx
            | Self::MarginBottom
            | Self::MarginTop
            | Self::MarginLeft
            | Self::MarginRight
            | Self::IconSpacing
            | Self::IconSize
            | Self::BorderWidth
            | Self::Radius
            | Self::LauncherIconSize
            | Self::LauncherHoverBgSize => "px",
            Self::Magnification | Self::RiseSpacing => "×",
            Self::Spread => "icons",
            Self::WorkspaceCount => "ws",
        }
    }

    /// Formats the current `DockConfig` value for the inline numeric `Entry`.
    pub fn format_input(self, cfg: &DockConfig) -> String {
        match self {
            Self::HotspotDelay => cfg.hotspot_delay.min(3000).to_string(),
            Self::ExclusiveZonePx => match cfg.exclusive_zone {
                ExclusiveZone::Fixed(px) => px.clamp(16, 160).to_string(),
                _ => "48".to_string(),
            },
            Self::MarginBottom => cfg.margins.bottom.min(100).to_string(),
            Self::MarginTop => cfg.margins.top.min(100).to_string(),
            Self::MarginLeft => cfg.margins.left.min(100).to_string(),
            Self::MarginRight => cfg.margins.right.min(100).to_string(),
            Self::Magnification => format!("{:.2}", 1.0 + cfg.magnification.clamp(0.0, 2.0)),
            Self::Spread => cfg.spread.clamp(1, 6).to_string(),
            Self::RiseSpacing => format!("{:.2}", cfg.rise_spacing.clamp(0.0, 2.0)),
            Self::IconSpacing => cfg.icon_spacing.min(24).to_string(),
            Self::IconSize => cfg.icon_size.clamp(16, 128).to_string(),
            Self::BorderWidth => cfg.theme.border_width.min(6).to_string(),
            Self::Radius => cfg.theme.radius.min(32).to_string(),
            Self::LauncherIconSize => cfg.launcher_icon_size.min(96).to_string(),
            Self::LauncherHoverBgSize => cfg.launcher_hover_bg_size.min(96).to_string(),
            Self::WorkspaceCount => cfg.workspace_count.clamp(1, 20).to_string(),
        }
    }

    /// Parses exact in-range user input while typing; returns `true` and updates `cfg` if valid.
    pub fn try_apply_exact(self, raw: &str, cfg: &mut DockConfig) -> bool {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return false;
        }
        match self {
            Self::Magnification => {
                let Ok(peak) = trimmed.parse::<f64>() else {
                    return false;
                };
                if !peak.is_finite() || !(1.0..=3.0).contains(&peak) {
                    return false;
                }
                cfg.magnification = ((peak - 1.0) * 100.0).round() / 100.0;
                true
            }
            Self::RiseSpacing => {
                let Ok(val) = trimmed.parse::<f64>() else {
                    return false;
                };
                if !val.is_finite() || !(0.0..=2.0).contains(&val) {
                    return false;
                }
                cfg.rise_spacing = (val * 100.0).round() / 100.0;
                true
            }
            _ => {
                let Ok(val) = trimmed.parse::<u32>() else {
                    return false;
                };
                let (lo, hi) = self.u32_bounds();
                if val < lo || val > hi {
                    return false;
                }
                self.set_u32(cfg, val);
                true
            }
        }
    }

    /// Commits on Enter/Focus-out, clamping numeric inputs into valid range.
    pub fn commit_clamped(self, raw: &str, cfg: &mut DockConfig) {
        let trimmed = raw.trim();
        match self {
            Self::Magnification => {
                if let Ok(peak) = trimmed.parse::<f64>()
                    && peak.is_finite()
                {
                    let clamped = peak.clamp(1.0, 3.0);
                    cfg.magnification = ((clamped - 1.0) * 100.0).round() / 100.0;
                }
            }
            Self::RiseSpacing => {
                if let Ok(val) = trimmed.parse::<f64>()
                    && val.is_finite()
                {
                    cfg.rise_spacing = (val.clamp(0.0, 2.0) * 100.0).round() / 100.0;
                }
            }
            _ => {
                if let Ok(val) = trimmed.parse::<f64>()
                    && val.is_finite()
                {
                    let (lo, hi) = self.u32_bounds();
                    let clamped = (val.round() as i64).clamp(i64::from(lo), i64::from(hi)) as u32;
                    self.set_u32(cfg, clamped);
                }
            }
        }
    }

    const fn u32_bounds(self) -> (u32, u32) {
        match self {
            Self::HotspotDelay => (0, 3000),
            Self::ExclusiveZonePx => (16, 160),
            Self::MarginBottom | Self::MarginTop | Self::MarginLeft | Self::MarginRight => (0, 100),
            Self::Spread => (1, 6),
            Self::IconSpacing => (0, 24),
            Self::IconSize => (16, 128),
            Self::BorderWidth => (0, 6),
            Self::Radius => (0, 32),
            Self::LauncherIconSize | Self::LauncherHoverBgSize => (0, 96),
            Self::WorkspaceCount => (1, 20),
            Self::Magnification | Self::RiseSpacing => (0, 0),
        }
    }

    fn set_u32(self, cfg: &mut DockConfig, val: u32) {
        match self {
            Self::HotspotDelay => cfg.hotspot_delay = val,
            Self::ExclusiveZonePx => cfg.exclusive_zone = ExclusiveZone::Fixed(val),
            Self::MarginBottom => cfg.margins.bottom = val,
            Self::MarginTop => cfg.margins.top = val,
            Self::MarginLeft => cfg.margins.left = val,
            Self::MarginRight => cfg.margins.right = val,
            Self::Spread => cfg.spread = val,
            Self::IconSpacing => cfg.icon_spacing = val,
            Self::IconSize => cfg.icon_size = val,
            Self::BorderWidth => cfg.theme.border_width = val,
            Self::Radius => cfg.theme.radius = val,
            Self::LauncherIconSize => cfg.launcher_icon_size = val,
            Self::LauncherHoverBgSize => cfg.launcher_hover_bg_size = val,
            Self::WorkspaceCount => cfg.workspace_count = val,
            Self::Magnification | Self::RiseSpacing => {}
        }
    }
}

/// Extracts a clean display label from a window class or reverse-DNS app ID.
pub fn friendly_app_label(class_name: &str) -> String {
    let trimmed = class_name.trim();
    if trimmed.is_empty() {
        return "Application".to_string();
    }

    let without_desktop = trimmed
        .strip_suffix(".desktop")
        .or_else(|| trimmed.strip_suffix(".DESKTOP"))
        .unwrap_or(trimmed);

    let tail = without_desktop
        .rsplit('.')
        .find(|seg| !seg.trim().is_empty())
        .unwrap_or(without_desktop)
        .trim();

    if tail.is_empty() {
        return "Application".to_string();
    }

    let normalized = tail.replace('_', " ");
    let mut out = String::with_capacity(normalized.len());
    for word in normalized.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        let mut chars = word.chars();
        if let Some(first) = chars.next() {
            for upper in first.to_uppercase() {
                out.push(upper);
            }
            out.push_str(chars.as_str());
        }
    }

    if out.is_empty() {
        "Application".to_string()
    } else {
        out
    }
}

/// Summary of reconciling external disk changes (`config.ini` / `pinned`) into [`SettingsModel`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExternalSyncOutcome {
    pub config_updated: bool,
    pub pinned_updated: bool,
    pub icons_invalidated: bool,
    pub config_conflict_kept_local: bool,
    pub pinned_conflict_kept_local: bool,
}

/// Complete pure-Rust state of `snappy-settings`.
#[derive(Debug, Clone)]
pub struct SettingsModel {
    pub config: DockConfig,
    pub initial_config: DockConfig,
    pub last_saved_config: DockConfig,
    pub config_path: Option<PathBuf>,

    pub pinned: Vec<PinnedEntry>,
    pub initial_pinned: Vec<PinnedEntry>,
    pub last_saved_pinned: Vec<PinnedEntry>,
    pub pinned_path: Option<PathBuf>,

    pub active_page: Page,
    pub dark_mode: bool,
    pub live_apply: bool,
    pub dock_status: DockStatus,

    pub icon_themes: Vec<String>,
    pub installed_apps: Vec<DesktopAppInfo>,
    pub app_search: String,
}

impl SettingsModel {
    /// Loads `config.ini`, `pinned`, XDG themes, installed desktop apps, and dock IPC status.
    pub fn load_from_disk() -> Self {
        let config_path = default_config_path();
        let pinned_path = default_pinned_path();

        let config = match config_path.as_deref() {
            Some(path) => {
                let res = DockConfig::load_from_path(path);
                for w in &res.warnings {
                    tracing::warn!("{w}");
                }
                res.config
            }
            None => DockConfig::default(),
        };

        let mut state = DockState::new();
        if let Some(ref p_path) = pinned_path
            && let Err(err) = state.load_pinned_from_path(p_path)
        {
            tracing::warn!("Failed to load pinned file {}: {err}", p_path.display());
        }
        let pinned = state.pinned;

        let dock_status = query_dock_status();
        let icon_themes = build_theme_picker_list(&config);
        let installed_apps = list_installed_apps();

        Self {
            initial_config: config.clone(),
            last_saved_config: config.clone(),
            config_path,
            initial_pinned: pinned.clone(),
            last_saved_pinned: pinned.clone(),
            pinned_path,
            active_page: Page::Layout,
            dark_mode: true,
            live_apply: true,
            dock_status,
            icon_themes,
            installed_apps,
            app_search: String::new(),
            config,
            pinned,
        }
    }

    /// Creates an in-memory model for deterministic unit testing without touching disk or IPC.
    #[cfg(test)]
    pub fn for_test(config: DockConfig, pinned: Vec<PinnedEntry>) -> Self {
        Self {
            initial_config: config.clone(),
            last_saved_config: config.clone(),
            config_path: None,
            initial_pinned: pinned.clone(),
            last_saved_pinned: pinned.clone(),
            pinned_path: None,
            active_page: Page::Layout,
            dark_mode: true,
            live_apply: false,
            dock_status: DockStatus::NotRunning,
            icon_themes: vec!["default".to_string()],
            installed_apps: Vec::new(),
            app_search: String::new(),
            config,
            pinned,
        }
    }

    pub fn has_unsaved_changes(&self) -> bool {
        self.config != self.last_saved_config || self.pinned != self.last_saved_pinned
    }

    pub fn differs_from_session_start(&self) -> bool {
        self.config != self.initial_config || self.pinned != self.initial_pinned
    }

    pub fn filtered_installed_apps(&self) -> Vec<&DesktopAppInfo> {
        let query = self.app_search.trim().to_ascii_lowercase();
        self.installed_apps
            .iter()
            .filter(|app| {
                query.is_empty()
                    || app.name.to_ascii_lowercase().contains(&query)
                    || app.class_name.to_ascii_lowercase().contains(&query)
                    || app.desktop_id.to_ascii_lowercase().contains(&query)
            })
            .take(MAX_VISIBLE_SEARCH_APPS)
            .collect()
    }

    pub fn is_pinned(&self, class_name: &str) -> bool {
        self.pinned
            .iter()
            .any(|p| p.class_name.eq_ignore_ascii_case(class_name))
    }

    pub fn move_pinned(&mut self, from: usize, to: usize) -> bool {
        if from < self.pinned.len() && to < self.pinned.len() && from != to {
            let entry = self.pinned.remove(from);
            self.pinned.insert(to, entry);
            true
        } else {
            false
        }
    }

    pub fn move_pinned_left(&mut self, idx: usize) -> bool {
        if idx > 0 && idx < self.pinned.len() {
            self.pinned.swap(idx, idx - 1);
            true
        } else {
            false
        }
    }

    pub fn move_pinned_right(&mut self, idx: usize) -> bool {
        if idx + 1 < self.pinned.len() {
            self.pinned.swap(idx, idx + 1);
            true
        } else {
            false
        }
    }

    pub fn unpin_at(&mut self, idx: usize) -> Option<PinnedEntry> {
        if idx < self.pinned.len() {
            Some(self.pinned.remove(idx))
        } else {
            None
        }
    }

    pub fn pin_app(&mut self, class_name: &str) -> bool {
        let trimmed = class_name.trim();
        if !trimmed.is_empty() && !self.is_pinned(trimmed) {
            self.pinned.push(PinnedEntry {
                class_name: trimmed.to_string(),
                icon: trimmed.to_string(),
            });
            true
        } else {
            false
        }
    }

    pub fn set_icon_override(&mut self, class_name: &str, icon: &str) -> bool {
        let key = class_name.trim().to_ascii_lowercase();
        let val = icon.trim().to_string();
        if key.is_empty() {
            return false;
        }
        if val.is_empty() {
            self.config.icon_overrides.remove(&key).is_some()
        } else {
            self.config.icon_overrides.insert(key, val);
            true
        }
    }

    pub fn remove_icon_override(&mut self, class_name: &str) -> bool {
        let key = class_name.trim().to_ascii_lowercase();
        self.config.icon_overrides.remove(&key).is_some()
    }

    pub fn revert_session(&mut self) {
        self.config = self.initial_config.clone();
        self.pinned = self.initial_pinned.clone();
        self.refresh_theme_picker_list();
    }

    pub fn reset_defaults(&mut self) {
        self.config = DockConfig::default();
        self.refresh_theme_picker_list();
    }

    pub fn refresh_theme_picker_list(&mut self) {
        self.icon_themes = build_theme_picker_list(&self.config);
    }

    /// Saves modified `config.ini` / `pinned` to disk and sends `ControlCommand::Reload`.
    pub fn save_and_reload(&mut self) -> Result<&'static str, String> {
        let config_dirty = self.config != self.last_saved_config;
        let pinned_dirty = self.pinned != self.last_saved_pinned;

        if config_dirty {
            let Some(ref path) = self.config_path else {
                return Err("Config path unavailable".to_string());
            };
            self.config
                .save_to_path(path)
                .map_err(|err| format!("Save failed: {err}"))?;
            self.last_saved_config = self.config.clone();
        }

        if pinned_dirty {
            let Some(ref path) = self.pinned_path else {
                return Err("Pinned path unavailable".to_string());
            };
            let state = DockState {
                pinned: self.pinned.clone(),
                ..Default::default()
            };
            state
                .save_pinned_to_path(path)
                .map_err(|err| format!("Save pinned failed: {err}"))?;
            self.last_saved_pinned = self.pinned.clone();
        }

        if config_dirty || pinned_dirty {
            match send_control_command(ControlCommand::Reload) {
                Ok(_) => {
                    self.dock_status = query_dock_status();
                    Ok("Applied ✓")
                }
                Err(err) if err.is_not_running() => {
                    self.dock_status = DockStatus::NotRunning;
                    Ok("Saved (dock not running)")
                }
                Err(err) => {
                    self.dock_status = DockStatus::Error(err.to_string());
                    Err(format!("Saved, reload failed: {err}"))
                }
            }
        } else {
            Ok("Up to date ✓")
        }
    }

    pub fn refresh_status(&mut self) {
        self.dock_status = query_dock_status();
    }

    pub fn reload_dock(&mut self) -> Result<&'static str, &'static str> {
        match send_control_command(ControlCommand::Reload) {
            Ok(_) => {
                self.dock_status = query_dock_status();
                Ok("Reloaded running dock ✓")
            }
            Err(err) => {
                self.dock_status = if err.is_not_running() {
                    DockStatus::NotRunning
                } else {
                    DockStatus::Error(err.to_string())
                };
                Err("Dock is not running")
            }
        }
    }

    pub fn toggle_dock_visibility(&mut self) -> Result<&'static str, &'static str> {
        match send_control_command(ControlCommand::Toggle) {
            Ok(_) => {
                self.dock_status = query_dock_status();
                Ok("Toggled dock visibility")
            }
            Err(err) => {
                self.dock_status = if err.is_not_running() {
                    DockStatus::NotRunning
                } else {
                    DockStatus::Error(err.to_string())
                };
                Err("Dock is not running")
            }
        }
    }

    pub fn start_dock(&mut self) -> Result<&'static str, String> {
        launch_snappy_dock_detached()?;
        std::thread::sleep(std::time::Duration::from_millis(250));
        self.dock_status = query_dock_status();
        Ok("Started Snappy Dock ✓")
    }

    /// Reconciles externally loaded `config.ini` / `pinned` snapshots against local edits.
    ///
    /// - Self-writes matching `last_saved_*` are treated as no-ops (zero echo loops).
    /// - Clean local files adopt disk state immediately (independently for config vs pinned).
    /// - Concurrent local edits perform a 3-way merge on `[IconOverrides]` and preserve
    ///   unsaved local changes on conflicting fields.
    pub fn reconcile_external(
        &mut self,
        disk_config: Option<DockConfig>,
        disk_pinned: Option<Vec<PinnedEntry>>,
    ) -> ExternalSyncOutcome {
        let mut outcome = ExternalSyncOutcome::default();

        if let Some(disk) = disk_config
            && disk != self.last_saved_config
        {
            if self.config == self.last_saved_config {
                let icons_changed = disk.icon_theme != self.config.icon_theme
                    || disk.icon_fallback != self.config.icon_fallback
                    || disk.icon_overrides != self.config.icon_overrides
                    || disk.icon_size != self.config.icon_size;
                self.config = disk.clone();
                self.last_saved_config = disk;
                self.refresh_theme_picker_list();
                outcome.config_updated = true;
                if icons_changed {
                    outcome.icons_invalidated = true;
                }
            } else {
                // 3-way merge [IconOverrides] per key so CLI icon overrides merge cleanly
                // even when other settings sliders/toggles have unsaved local edits.
                let all_keys: BTreeSet<String> = self
                    .last_saved_config
                    .icon_overrides
                    .keys()
                    .chain(disk.icon_overrides.keys())
                    .cloned()
                    .collect();
                for key in all_keys {
                    let base_v = self.last_saved_config.icon_overrides.get(&key);
                    let disk_v = disk.icon_overrides.get(&key);
                    let local_v = self.config.icon_overrides.get(&key);
                    if disk_v != base_v && local_v == base_v {
                        match disk_v {
                            Some(val) => {
                                self.config.icon_overrides.insert(key, val.clone());
                            }
                            None => {
                                self.config.icon_overrides.remove(&key);
                            }
                        }
                        outcome.config_updated = true;
                        outcome.icons_invalidated = true;
                    }
                }

                let mut disk_no_ov = disk.clone();
                disk_no_ov.icon_overrides = self.last_saved_config.icon_overrides.clone();
                if disk_no_ov != self.last_saved_config {
                    outcome.config_conflict_kept_local = true;
                }
                self.last_saved_config = disk;
            }
        }

        if let Some(disk) = disk_pinned
            && disk != self.last_saved_pinned
        {
            if self.pinned == self.last_saved_pinned {
                self.pinned = disk.clone();
                self.last_saved_pinned = disk;
                outcome.pinned_updated = true;
            } else {
                self.last_saved_pinned = disk;
                outcome.pinned_conflict_kept_local = true;
            }
        }

        outcome
    }

    /// Reads `config.ini` and/or `pinned` from disk safely and reconciles external edits.
    pub fn reconcile_external_disk(
        &mut self,
        check_config: bool,
        check_pinned: bool,
    ) -> ExternalSyncOutcome {
        let disk_config = if check_config {
            match self.config_path.as_deref() {
                Some(path) => match std::fs::read_to_string(path) {
                    Ok(contents) => {
                        let res = DockConfig::parse_ini_str(&contents);
                        for w in &res.warnings {
                            tracing::warn!("External config reload warning: {w}");
                        }
                        Some(res.config)
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                        Some(DockConfig::default())
                    }
                    Err(err) => {
                        tracing::warn!("Failed to read config {}: {err}", path.display());
                        None
                    }
                },
                None => None,
            }
        } else {
            None
        };

        let disk_pinned = if check_pinned {
            match self.pinned_path.as_deref() {
                Some(path) => {
                    let mut state = DockState::new();
                    match state.load_pinned_from_path(path) {
                        Ok(_) => Some(state.pinned),
                        Err(err) => {
                            tracing::warn!("Failed to read pinned {}: {err}", path.display());
                            None
                        }
                    }
                }
                None => None,
            }
        } else {
            None
        };

        self.reconcile_external(disk_config, disk_pinned)
    }
}

pub fn query_dock_status() -> DockStatus {
    match send_control_command(ControlCommand::Status) {
        Ok(reply) => DockStatus::Running(reply),
        Err(err) if err.is_not_running() => DockStatus::NotRunning,
        Err(err) => DockStatus::Error(err.to_string()),
    }
}

pub fn launch_snappy_dock_detached() -> Result<(), String> {
    let sibling = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("snappy-dock")))
        .filter(|candidate| candidate.is_file());
    let program = sibling.unwrap_or_else(|| PathBuf::from("snappy-dock"));
    Command::new(&program)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("Failed to start '{}': {err}", program.display()))
}

pub fn build_theme_picker_list(cfg: &DockConfig) -> Vec<String> {
    let mut list = vec!["default".to_string()];
    for theme in list_installed_icon_themes() {
        if !list
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&theme))
        {
            list.push(theme);
        }
    }
    let current = cfg.icon_theme.trim();
    if !current.is_empty()
        && !list
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(current))
    {
        list.push(current.to_string());
    }
    list
}

#[cfg(test)]
mod tests {
    use snappy_core::config::DockMode;

    use super::*;

    #[test]
    fn numeric_field_roundtrip_and_clamp() {
        let mut cfg = DockConfig::default();

        assert!(NumericField::Magnification.try_apply_exact("1.85", &mut cfg));
        assert!((cfg.magnification - 0.85).abs() < 1e-6);
        assert_eq!(NumericField::Magnification.format_input(&cfg), "1.85");

        assert!(!NumericField::Magnification.try_apply_exact("4.50", &mut cfg));
        NumericField::Magnification.commit_clamped("4.50", &mut cfg);
        assert!((cfg.magnification - 2.0).abs() < 1e-6);

        assert!(!NumericField::IconSize.try_apply_exact("999", &mut cfg));
        NumericField::IconSize.commit_clamped("999", &mut cfg);
        assert_eq!(cfg.icon_size, 128);

        assert!(NumericField::ExclusiveZonePx.try_apply_exact("54", &mut cfg));
        assert_eq!(cfg.exclusive_zone, ExclusiveZone::Fixed(54));
    }

    #[test]
    fn revert_restores_session_while_reset_restores_defaults_keeping_pinned() {
        let custom = DockConfig {
            icon_size: 64,
            mode: DockMode::Snappy,
            ..Default::default()
        };
        let pinned = vec![PinnedEntry {
            class_name: "firefox".to_string(),
            icon: "firefox".to_string(),
        }];

        let mut model = SettingsModel::for_test(custom.clone(), pinned.clone());
        assert!(!model.differs_from_session_start());
        assert!(!model.has_unsaved_changes());

        model.config.icon_size = 36;
        assert!(model.pin_app("kitty"));
        assert_eq!(model.config.icon_size, 36);
        assert_eq!(model.pinned.len(), 2);
        assert!(model.differs_from_session_start());

        model.reset_defaults();
        assert_eq!(model.config.icon_size, DockConfig::default().icon_size);
        assert_eq!(model.pinned.len(), 2);

        model.revert_session();
        assert_eq!(model.config, custom);
        assert_eq!(model.pinned, pinned);
        assert!(!model.differs_from_session_start());
    }

    #[test]
    fn move_pinned_reorders_arbitrarily_and_ignores_oob() {
        let pinned = vec![
            PinnedEntry {
                class_name: "firefox".to_string(),
                icon: "firefox".to_string(),
            },
            PinnedEntry {
                class_name: "kitty".to_string(),
                icon: "kitty".to_string(),
            },
            PinnedEntry {
                class_name: "code".to_string(),
                icon: "code".to_string(),
            },
        ];
        let mut model = SettingsModel::for_test(DockConfig::default(), pinned);

        assert!(model.move_pinned(0, 2));
        let order: Vec<&str> = model.pinned.iter().map(|p| p.class_name.as_str()).collect();
        assert_eq!(order, vec!["kitty", "code", "firefox"]);

        assert!(model.move_pinned(2, 0));
        let order: Vec<&str> = model.pinned.iter().map(|p| p.class_name.as_str()).collect();
        assert_eq!(order, vec!["firefox", "kitty", "code"]);

        assert!(!model.move_pinned(0, 99));
        let order: Vec<&str> = model.pinned.iter().map(|p| p.class_name.as_str()).collect();
        assert_eq!(order, vec!["firefox", "kitty", "code"]);
    }

    #[test]
    fn friendly_label_extracts_tail_and_formats_cleanly() {
        assert_eq!(friendly_app_label("org.gnome.Nautilus"), "Nautilus");
        assert_eq!(
            friendly_app_label("com.mitchellh.ghostty.desktop"),
            "Ghostty"
        );
        assert_eq!(friendly_app_label("code_oss"), "Code Oss");
        assert_eq!(friendly_app_label("   "), "Application");
        assert_eq!(friendly_app_label(""), "Application");
    }

    #[test]
    fn icon_override_add_and_remove_case_insensitive() {
        let mut model = SettingsModel::for_test(DockConfig::default(), Vec::new());
        assert!(model.set_icon_override("  FireFox  ", "firefox-nightly"));
        assert_eq!(
            model
                .config
                .icon_overrides
                .get("firefox")
                .map(String::as_str),
            Some("firefox-nightly")
        );
        assert!(model.remove_icon_override("FIREFOX"));
        assert!(!model.config.icon_overrides.contains_key("firefox"));
    }

    #[test]
    fn external_sync_ignores_self_write_echo() {
        let cfg = DockConfig::default();
        let pinned = vec![PinnedEntry {
            class_name: "firefox".into(),
            icon: "firefox".into(),
        }];
        let mut model = SettingsModel::for_test(cfg.clone(), pinned.clone());

        let outcome = model.reconcile_external(Some(cfg), Some(pinned));
        assert_eq!(outcome, ExternalSyncOutcome::default());
        assert!(!model.has_unsaved_changes());
    }

    #[test]
    fn external_sync_adopts_pinned_and_config_changes_independently() {
        let mut model = SettingsModel::for_test(
            DockConfig::default(),
            vec![PinnedEntry {
                class_name: "firefox".into(),
                icon: "firefox".into(),
            }],
        );
        // User has an unsaved local slider edit in config, while pinned is clean.
        model.config.magnification = 1.25;

        let new_disk_pinned = vec![
            PinnedEntry {
                class_name: "firefox".into(),
                icon: "firefox".into(),
            },
            PinnedEntry {
                class_name: "kitty".into(),
                icon: "kitty".into(),
            },
        ];

        let outcome = model.reconcile_external(None, Some(new_disk_pinned.clone()));
        assert!(outcome.pinned_updated);
        assert!(!outcome.config_updated);
        assert!(!outcome.pinned_conflict_kept_local);
        assert_eq!(model.pinned, new_disk_pinned);
        assert_eq!(model.config.magnification, 1.25);
        assert!(model.has_unsaved_changes());
    }

    #[test]
    fn external_sync_three_way_merges_icon_overrides_without_losing_local_edits() {
        let mut base_cfg = DockConfig::default();
        base_cfg
            .icon_overrides
            .insert("kitty".into(), "terminal".into());

        let mut model = SettingsModel::for_test(base_cfg.clone(), Vec::new());
        // Local unsaved edit on a slider + a different override key.
        model.config.icon_spacing = 6;
        model
            .config
            .icon_overrides
            .insert("code".into(), "vscode".into());

        // External CLI added firefox override and removed kitty override.
        let mut disk_cfg = base_cfg;
        disk_cfg.icon_overrides.remove("kitty");
        disk_cfg
            .icon_overrides
            .insert("firefox".into(), "firefox-nightly".into());

        let outcome = model.reconcile_external(Some(disk_cfg), None);
        assert!(outcome.config_updated);
        assert!(outcome.icons_invalidated);
        assert!(!outcome.config_conflict_kept_local);
        assert_eq!(model.config.icon_spacing, 6);
        assert_eq!(
            model.config.icon_overrides.get("code").map(String::as_str),
            Some("vscode")
        );
        assert_eq!(
            model
                .config
                .icon_overrides
                .get("firefox")
                .map(String::as_str),
            Some("firefox-nightly")
        );
        assert!(!model.config.icon_overrides.contains_key("kitty"));
        assert!(model.has_unsaved_changes());
    }

    #[test]
    fn external_sync_preserves_unsaved_local_pinned_conflict() {
        let initial_pinned = vec![PinnedEntry {
            class_name: "firefox".into(),
            icon: "firefox".into(),
        }];
        let mut model = SettingsModel::for_test(DockConfig::default(), initial_pinned);
        model.pin_app("code");

        let disk_pinned = vec![
            PinnedEntry {
                class_name: "firefox".into(),
                icon: "firefox".into(),
            },
            PinnedEntry {
                class_name: "kitty".into(),
                icon: "kitty".into(),
            },
        ];

        let outcome = model.reconcile_external(None, Some(disk_pinned.clone()));
        assert!(!outcome.pinned_updated);
        assert!(outcome.pinned_conflict_kept_local);
        assert_eq!(model.pinned.len(), 2);
        assert_eq!(model.pinned[1].class_name, "code");
        assert_eq!(model.last_saved_pinned, disk_pinned);
        assert!(model.has_unsaved_changes());
    }
}
