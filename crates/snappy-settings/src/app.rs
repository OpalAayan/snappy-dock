//! Elm architecture state, update logic, debounced Live Apply, shortcuts, and root shell layout.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use iced::alignment::Vertical;
use iced::keyboard::{self, key};
use iced::time;
use iced::widget::{
    button, column, container, mouse_area, row, scrollable, space, text,
};
use iced::window;
use iced::{Alignment, Element, Length, Padding, Subscription, Task, Theme};

use snappy_core::color::Color;
use snappy_core::config::{
    Alignment as DockAlignment, AutoHideMode, DockConfig, DockMode, ExclusiveZone, FontWeight,
    LauncherPos, Layer, MagnificationCurve, Position, WmKind, default_config_path,
};
use snappy_core::ipc::{ControlCommand, send_control_command};
use snappy_core::state::{DockState, PinnedEntry, default_pinned_path};
use snappy_icons::{DesktopAppInfo, list_installed_apps, list_installed_icon_themes};

use crate::icons::{AppIconLoader, IconBatchResult, IconRequest, UiIcon};
use crate::pages::{self, ColorChannel, ColorField, ExclusiveZoneKind, Page};
use crate::presets::PRESETS;
use crate::theme::{
    Palette, badge_pill, build_iced_theme, close_button, divider_line, header_container,
    inset_card, nav_pill, primary_pill_button, scrollable_style, sidebar_container,
    tonal_pill_button, toggler_style, window_frame,
};

const LIVE_APPLY_DEBOUNCE: Duration = Duration::from_millis(150);
const TOAST_DURATION: Duration = Duration::from_millis(2200);
const MAX_VISIBLE_SEARCH_APPS: usize = 24;

/// Live connection state of the `snappy-dock` process over `snappy-dock.sock`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DockStatus {
    Running(String),
    NotRunning,
    Error(String),
}

/// Toast banner feedback rendered concisely in the top bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToastState {
    pub message: String,
    pub is_error: bool,
    pub expires_at: Instant,
}

/// All interactive UI messages.
#[derive(Debug, Clone)]
pub enum Message {
    // Window & Navigation
    SelectPage(Page),
    ToggleDarkMode,
    DragWindow,
    CloseWindow,
    Keyboard(keyboard::Event),
    Tick(Instant),

    // Persistence & Dock IPC
    ToggleLiveApply(bool),
    ApplyNow,
    RevertSession,
    ResetDefaults,
    RefreshStatus,
    ReloadDock,
    ToggleDockVisibility,
    StartDock,

    // Page 1: Layout & Visibility
    SetPosition(Position),
    SetAlignment(DockAlignment),
    SetFullWidth(bool),
    SetLayer(Layer),
    SetAutoHideMode(AutoHideMode),
    SetHotspotDelay(u32),
    SetExclusiveZoneKind(ExclusiveZoneKind),
    SetExclusiveZonePx(u32),
    SetMarginTop(u32),
    SetMarginBottom(u32),
    SetMarginLeft(u32),
    SetMarginRight(u32),

    // Page 2: Snappy & Motion
    SetMode(DockMode),
    SetCurve(MagnificationCurve),
    SetMagnification(f64),
    SetSpread(u32),
    SetRiseSpacing(f64),
    SetIconSpacing(u32),
    SetContractDelay(u32),

    // Page 3: Appearance & Theme
    ApplyPreset(usize),
    SetIconSize(u32),
    SelectIconTheme(String),
    SetIconThemeCustom(String),
    SetIconFallback(String),
    SetFontFamily(String),
    SetFontWeight(FontWeight),
    SetBorderWidth(u32),
    SetRadius(u32),
    ToggleCustomColors,
    ToggleColorDrawer(ColorField),
    ColorHexEdited(ColorField, String),
    ColorChannelChanged {
        field: ColorField,
        channel: ColorChannel,
        value: u8,
    },

    // Page 4: Launcher & System
    SetLauncherPos(LauncherPos),
    SetLauncherCmd(String),
    SetLauncherIcon(String),
    SetLauncherIconSize(u32),
    SetLauncherHoverBg(bool),
    SetLauncherHoverBgSize(u32),
    SetIconHoverBg(bool),
    SetWorkspaceCount(u32),
    SetWmKind(WmKind),

    // Page 5: Pinned Apps & Overrides
    MovePinnedLeft(usize),
    MovePinnedRight(usize),
    UnpinAt(usize),
    PinApp(String),
    SearchAppsChanged(String),
    OverrideClassChanged(String),
    OverrideIconChanged(String),
    AddIconOverride,
    RemoveIconOverride(String),
    IconsLoaded(IconBatchResult),
}

/// Complete settings application state.
pub struct SettingsApp {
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
    pub debounce_deadline: Option<Instant>,
    pub toast: Option<ToastState>,
    pub dock_status: DockStatus,

    pub show_custom_colors: bool,
    pub expanded_color: Option<ColorField>,
    pub color_inputs: HashMap<ColorField, String>,
    pub invalid_colors: HashSet<ColorField>,

    pub icon_themes: Vec<String>,
    pub installed_apps: Vec<DesktopAppInfo>,
    pub app_search: String,
    pub override_class_input: String,
    pub override_icon_input: String,
    pub app_icons: AppIconLoader,
}

impl SettingsApp {
    /// Initializes `SettingsApp` from disk config, pinned list, installed themes/apps, and live dock IPC.
    pub fn boot() -> (Self, Task<Message>) {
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

        let mut app = Self {
            initial_config: config.clone(),
            last_saved_config: config.clone(),
            config_path,
            initial_pinned: pinned.clone(),
            last_saved_pinned: pinned.clone(),
            pinned_path,
            active_page: Page::Layout,
            dark_mode: true,
            live_apply: true,
            debounce_deadline: None,
            toast: None,
            dock_status,
            show_custom_colors: false,
            expanded_color: None,
            color_inputs: HashMap::new(),
            invalid_colors: HashSet::new(),
            icon_themes,
            installed_apps,
            app_search: String::new(),
            override_class_input: String::new(),
            override_icon_input: String::new(),
            app_icons: AppIconLoader::from_config(&config),
            config,
            pinned,
        };
        app.sync_color_inputs_from_config();
        let preload_task = app.preload_visible_icons();

        (app, preload_task)
    }

    /// Creates an in-memory `SettingsApp` for deterministic unit tests without hitting disk/IPC.
    #[cfg(test)]
    pub fn for_test(config: DockConfig, pinned: Vec<PinnedEntry>) -> Self {
        let mut app = Self {
            initial_config: config.clone(),
            last_saved_config: config.clone(),
            config_path: None,
            initial_pinned: pinned.clone(),
            last_saved_pinned: pinned.clone(),
            pinned_path: None,
            active_page: Page::Layout,
            dark_mode: true,
            live_apply: false,
            debounce_deadline: None,
            toast: None,
            dock_status: DockStatus::NotRunning,
            show_custom_colors: false,
            expanded_color: None,
            color_inputs: HashMap::new(),
            invalid_colors: HashSet::new(),
            icon_themes: vec!["default".to_string()],
            installed_apps: Vec::new(),
            app_search: String::new(),
            override_class_input: String::new(),
            override_icon_input: String::new(),
            app_icons: AppIconLoader::from_config(&config),
            config,
            pinned,
        };
        app.sync_color_inputs_from_config();
        app
    }

    pub fn palette(&self) -> Palette {
        Palette::for_dark_mode(self.dark_mode)
    }

    pub fn theme(&self) -> Theme {
        build_iced_theme(self.dark_mode)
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

    fn sync_color_inputs_from_config(&mut self) {
        self.invalid_colors.clear();
        for &field in ColorField::ALL {
            let hex = field.get(&self.config.theme).to_hex_string();
            self.color_inputs.insert(field, hex);
        }
    }

    fn preload_visible_icons(&mut self) -> Task<Message> {
        let mut reqs: Vec<IconRequest> = self
            .pinned
            .iter()
            .map(|p| IconRequest::Class(p.class_name.clone()))
            .collect();

        for app in self.filtered_installed_apps() {
            reqs.push(IconRequest::ClassOrName {
                class: app.class_name.clone(),
                icon: app.icon.clone(),
            });
        }

        self.app_icons.request(reqs).map(Message::IconsLoaded)
    }

    fn mark_edited(&mut self) {
        if self.live_apply {
            self.debounce_deadline = Some(Instant::now() + LIVE_APPLY_DEBOUNCE);
        }
    }

    fn set_toast(&mut self, msg: impl Into<String>, is_error: bool) {
        self.toast = Some(ToastState {
            message: msg.into(),
            is_error,
            expires_at: Instant::now() + TOAST_DURATION,
        });
    }

    fn apply_changes_to_disk(&mut self, show_toast: bool) {
        self.debounce_deadline = None;

        let config_dirty = self.config != self.last_saved_config;
        let pinned_dirty = self.pinned != self.last_saved_pinned;

        if config_dirty {
            let Some(ref path) = self.config_path else {
                self.set_toast("Config path unavailable", true);
                return;
            };
            if let Err(err) = self.config.save_to_path(path) {
                tracing::warn!("Failed saving {}: {err}", path.display());
                self.set_toast(format!("Save failed: {err}"), true);
                return;
            }
            self.last_saved_config = self.config.clone();
        }

        if pinned_dirty {
            let Some(ref path) = self.pinned_path else {
                self.set_toast("Pinned path unavailable", true);
                return;
            };
            let state = DockState {
                pinned: self.pinned.clone(),
                ..Default::default()
            };
            if let Err(err) = state.save_pinned_to_path(path) {
                tracing::warn!("Failed saving {}: {err}", path.display());
                self.set_toast(format!("Save pinned failed: {err}"), true);
                return;
            }
            self.last_saved_pinned = self.pinned.clone();
        }

        if config_dirty || pinned_dirty {
            match send_control_command(ControlCommand::Reload) {
                Ok(_) => {
                    self.dock_status = query_dock_status();
                    if show_toast {
                        self.set_toast("Applied ✓", false);
                    }
                }
                Err(err) if err.is_not_running() => {
                    self.dock_status = DockStatus::NotRunning;
                    if show_toast {
                        self.set_toast("Saved (dock not running)", false);
                    }
                }
                Err(err) => {
                    self.dock_status = DockStatus::Error(err.to_string());
                    self.set_toast(format!("Saved, reload failed: {err}"), true);
                }
            }
        } else if show_toast {
            self.set_toast("Up to date ✓", false);
        }
    }

    fn reload_icon_loader(&mut self) -> Task<Message> {
        self.app_icons.reload_from_config(&self.config);
        self.preload_visible_icons()
    }

    /// Elm `update` handler.
    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::SelectPage(page) => {
                self.active_page = page;
                if page == Page::Pinned {
                    return self.preload_visible_icons();
                }
            }
            Message::ToggleDarkMode => {
                self.dark_mode = !self.dark_mode;
            }
            Message::DragWindow => {
                return window::oldest().and_then(window::drag);
            }
            Message::CloseWindow => {
                return iced::exit();
            }
            Message::Keyboard(ev) => {
                return self.handle_keyboard(ev);
            }
            Message::Tick(now) => {
                if let Some(deadline) = self.debounce_deadline
                    && now >= deadline
                {
                    self.apply_changes_to_disk(true);
                }
                if let Some(ref toast) = self.toast
                    && now >= toast.expires_at
                {
                    self.toast = None;
                }
            }

            // Persistence & Dock IPC
            Message::ToggleLiveApply(enabled) => {
                self.live_apply = enabled;
                if enabled && self.has_unsaved_changes() {
                    self.debounce_deadline = Some(Instant::now() + LIVE_APPLY_DEBOUNCE);
                } else if !enabled {
                    self.debounce_deadline = None;
                }
            }
            Message::ApplyNow => {
                self.apply_changes_to_disk(true);
            }
            Message::RevertSession => {
                self.config = self.initial_config.clone();
                self.pinned = self.initial_pinned.clone();
                self.expanded_color = None;
                self.sync_color_inputs_from_config();
                let task = self.reload_icon_loader();
                self.set_toast("Reverted to session start", false);
                self.mark_edited();
                return task;
            }
            Message::ResetDefaults => {
                self.config = DockConfig::default();
                self.expanded_color = None;
                self.sync_color_inputs_from_config();
                let task = self.reload_icon_loader();
                self.set_toast("Reset to defaults", false);
                self.mark_edited();
                return task;
            }
            Message::RefreshStatus => {
                self.dock_status = query_dock_status();
            }
            Message::ReloadDock => match send_control_command(ControlCommand::Reload) {
                Ok(_) => {
                    self.dock_status = query_dock_status();
                    self.set_toast("Reloaded running dock ✓", false);
                }
                Err(err) => {
                    self.dock_status = if err.is_not_running() {
                        DockStatus::NotRunning
                    } else {
                        DockStatus::Error(err.to_string())
                    };
                    self.set_toast("Dock is not running", true);
                }
            },
            Message::ToggleDockVisibility => match send_control_command(ControlCommand::Toggle) {
                Ok(_) => {
                    self.dock_status = query_dock_status();
                    self.set_toast("Toggled dock visibility", false);
                }
                Err(err) => {
                    self.dock_status = if err.is_not_running() {
                        DockStatus::NotRunning
                    } else {
                        DockStatus::Error(err.to_string())
                    };
                    self.set_toast("Dock is not running", true);
                }
            },
            Message::StartDock => {
                match launch_snappy_dock_detached() {
                    Ok(()) => {
                        std::thread::sleep(Duration::from_millis(250));
                        self.dock_status = query_dock_status();
                        self.set_toast("Started Snappy Dock ✓", false);
                    }
                    Err(err) => {
                        self.set_toast(err, true);
                    }
                }
            }

            // Page 1: Layout & Visibility
            Message::SetPosition(pos) => {
                self.config.position = pos;
                self.mark_edited();
            }
            Message::SetAlignment(align) => {
                self.config.alignment = align;
                self.mark_edited();
            }
            Message::SetFullWidth(fw) => {
                self.config.full_width = fw;
                self.mark_edited();
            }
            Message::SetLayer(layer) => {
                self.config.layer = layer;
                self.mark_edited();
            }
            Message::SetAutoHideMode(mode) => {
                self.config.autohide_mode = mode;
                self.mark_edited();
            }
            Message::SetHotspotDelay(ms) => {
                self.config.hotspot_delay = ms.min(5000);
                self.mark_edited();
            }
            Message::SetExclusiveZoneKind(kind) => {
                self.config.exclusive_zone = match kind {
                    ExclusiveZoneKind::Off => ExclusiveZone::Off,
                    ExclusiveZoneKind::Auto => ExclusiveZone::Auto,
                    ExclusiveZoneKind::Fixed => {
                        let px = match self.config.exclusive_zone {
                            ExclusiveZone::Fixed(existing) if existing > 0 => existing,
                            _ => 48,
                        };
                        ExclusiveZone::Fixed(px)
                    }
                };
                self.mark_edited();
            }
            Message::SetExclusiveZonePx(px) => {
                self.config.exclusive_zone = ExclusiveZone::Fixed(px.max(1));
                self.mark_edited();
            }
            Message::SetMarginTop(v) => {
                self.config.margins.top = v;
                self.mark_edited();
            }
            Message::SetMarginBottom(v) => {
                self.config.margins.bottom = v;
                self.mark_edited();
            }
            Message::SetMarginLeft(v) => {
                self.config.margins.left = v;
                self.mark_edited();
            }
            Message::SetMarginRight(v) => {
                self.config.margins.right = v;
                self.mark_edited();
            }

            // Page 2: Snappy & Motion
            Message::SetMode(mode) => {
                self.config.mode = mode;
                self.mark_edited();
            }
            Message::SetCurve(curve) => {
                self.config.curve = curve;
                self.mark_edited();
            }
            Message::SetMagnification(mag) => {
                self.config.magnification = (mag * 20.0).round() / 20.0;
                self.mark_edited();
            }
            Message::SetSpread(spread) => {
                self.config.spread = spread.clamp(1, 6);
                self.mark_edited();
            }
            Message::SetRiseSpacing(rs) => {
                self.config.rise_spacing = (rs * 20.0).round() / 20.0;
                self.mark_edited();
            }
            Message::SetIconSpacing(sp) => {
                self.config.icon_spacing = sp;
                self.mark_edited();
            }
            Message::SetContractDelay(ms) => {
                self.config.contract_delay = ms.min(2000);
                self.mark_edited();
            }

            // Page 3: Appearance & Theme
            Message::ApplyPreset(idx) => {
                if let Some(preset) = PRESETS.get(idx) {
                    preset.apply_to(&mut self.config.theme);
                    self.sync_color_inputs_from_config();
                    self.set_toast(format!("Applied {} preset", preset.name), false);
                    self.mark_edited();
                }
            }
            Message::SetIconSize(sz) => {
                self.config.icon_size = sz.clamp(8, 256);
                self.mark_edited();
            }
            Message::SelectIconTheme(selected) => {
                self.config.icon_theme = if selected.eq_ignore_ascii_case("default") {
                    String::new()
                } else {
                    selected
                };
                let task = self.reload_icon_loader();
                self.mark_edited();
                return task;
            }
            Message::SetIconThemeCustom(val) => {
                self.config.icon_theme = if val.trim().eq_ignore_ascii_case("default") {
                    String::new()
                } else {
                    val.trim().to_string()
                };
                let task = self.reload_icon_loader();
                self.mark_edited();
                return task;
            }
            Message::SetIconFallback(val) => {
                self.config.icon_fallback = val;
                let task = self.reload_icon_loader();
                self.mark_edited();
                return task;
            }
            Message::SetFontFamily(family) => {
                self.config.font_family = family;
                self.mark_edited();
            }
            Message::SetFontWeight(weight) => {
                self.config.font_weight = weight;
                self.mark_edited();
            }
            Message::SetBorderWidth(bw) => {
                self.config.theme.border_width = bw;
                self.mark_edited();
            }
            Message::SetRadius(r) => {
                self.config.theme.radius = r;
                self.mark_edited();
            }
            Message::ToggleCustomColors => {
                self.show_custom_colors = !self.show_custom_colors;
                if !self.show_custom_colors {
                    self.expanded_color = None;
                }
            }
            Message::ToggleColorDrawer(field) => {
                self.expanded_color = if self.expanded_color == Some(field) {
                    None
                } else {
                    Some(field)
                };
            }
            Message::ColorHexEdited(field, raw) => {
                self.color_inputs.insert(field, raw.clone());
                match Color::parse(&raw) {
                    Ok(parsed) => {
                        self.invalid_colors.remove(&field);
                        field.set(&mut self.config.theme, parsed);
                        self.mark_edited();
                    }
                    Err(_) => {
                        self.invalid_colors.insert(field);
                    }
                }
            }
            Message::ColorChannelChanged {
                field,
                channel,
                value,
            } => {
                let mut c = field.get(&self.config.theme);
                match channel {
                    ColorChannel::R => c.r = value,
                    ColorChannel::G => c.g = value,
                    ColorChannel::B => c.b = value,
                    ColorChannel::A => c.a = value,
                }
                field.set(&mut self.config.theme, c);
                self.color_inputs.insert(field, c.to_hex_string());
                self.invalid_colors.remove(&field);
                self.mark_edited();
            }

            // Page 4: Launcher & System
            Message::SetLauncherPos(pos) => {
                self.config.launcher_pos = pos;
                self.mark_edited();
            }
            Message::SetLauncherCmd(cmd) => {
                self.config.launcher_cmd = cmd;
                self.mark_edited();
            }
            Message::SetLauncherIcon(icon) => {
                self.config.launcher_icon = icon;
                self.mark_edited();
            }
            Message::SetLauncherIconSize(sz) => {
                self.config.launcher_icon_size = sz;
                self.mark_edited();
            }
            Message::SetLauncherHoverBg(enabled) => {
                self.config.launcher_hover_bg = enabled;
                self.mark_edited();
            }
            Message::SetLauncherHoverBgSize(sz) => {
                self.config.launcher_hover_bg_size = sz;
                self.mark_edited();
            }
            Message::SetIconHoverBg(enabled) => {
                self.config.icon_hover_bg = enabled;
                self.mark_edited();
            }
            Message::SetWorkspaceCount(count) => {
                self.config.workspace_count = count.clamp(1, 20);
                self.mark_edited();
            }
            Message::SetWmKind(wm) => {
                self.config.wm = wm;
                self.mark_edited();
            }

            // Page 5: Pinned Apps & Overrides
            Message::MovePinnedLeft(idx) => {
                if idx > 0 && idx < self.pinned.len() {
                    self.pinned.swap(idx, idx - 1);
                    self.mark_edited();
                }
            }
            Message::MovePinnedRight(idx) => {
                if idx + 1 < self.pinned.len() {
                    self.pinned.swap(idx, idx + 1);
                    self.mark_edited();
                }
            }
            Message::UnpinAt(idx) => {
                if idx < self.pinned.len() {
                    self.pinned.remove(idx);
                    self.mark_edited();
                }
            }
            Message::PinApp(class_name) => {
                let trimmed = class_name.trim();
                if !trimmed.is_empty() && !self.is_pinned(trimmed) {
                    self.pinned.push(PinnedEntry {
                        class_name: trimmed.to_string(),
                        icon: trimmed.to_string(),
                    });
                    let task = self.preload_visible_icons();
                    self.mark_edited();
                    return task;
                }
            }
            Message::SearchAppsChanged(query) => {
                self.app_search = query;
                return self.preload_visible_icons();
            }
            Message::OverrideClassChanged(cls) => {
                self.override_class_input = cls;
            }
            Message::OverrideIconChanged(icon) => {
                self.override_icon_input = icon;
            }
            Message::AddIconOverride => {
                let cls = self.override_class_input.trim().to_ascii_lowercase();
                let icon = self.override_icon_input.trim().to_string();
                if !cls.is_empty() && !icon.is_empty() {
                    self.config.icon_overrides.insert(cls, icon);
                    self.override_class_input.clear();
                    self.override_icon_input.clear();
                    let task = self.reload_icon_loader();
                    self.mark_edited();
                    return task;
                }
            }
            Message::RemoveIconOverride(cls) => {
                if self.config.icon_overrides.remove(&cls).is_some() {
                    let task = self.reload_icon_loader();
                    self.mark_edited();
                    return task;
                }
            }
            Message::IconsLoaded(batch) => {
                self.app_icons.accept(batch);
            }
        }

        Task::none()
    }

    fn handle_keyboard(&mut self, event: keyboard::Event) -> Task<Message> {
        let keyboard::Event::KeyPressed {
            key,
            modifiers,
            ..
        } = event
        else {
            return Task::none();
        };

        if modifiers.control()
            && let keyboard::Key::Character(ref ch) = key
        {
            match ch.as_str() {
                "q" | "Q" => return iced::exit(),
                "s" | "S" => {
                    self.apply_changes_to_disk(true);
                    return Task::none();
                }
                _ => {}
            }
        }

        if modifiers.alt()
            && let keyboard::Key::Character(ref ch) = key
        {
            let target = match ch.as_str() {
                "1" => Some(Page::Layout),
                "2" => Some(Page::Snappy),
                "3" => Some(Page::Appearance),
                "4" => Some(Page::Launcher),
                "5" => Some(Page::Pinned),
                _ => None,
            };
            if let Some(page) = target {
                self.active_page = page;
                if page == Page::Pinned {
                    return self.preload_visible_icons();
                }
                return Task::none();
            }
        }

        if matches!(key, keyboard::Key::Named(key::Named::Escape)) {
            if self.expanded_color.is_some() {
                self.expanded_color = None;
            } else {
                return iced::exit();
            }
        }

        Task::none()
    }

    /// Event & debounce subscriptions (zero timer wakeups when completely idle).
    pub fn subscription(&self) -> Subscription<Message> {
        let kb = keyboard::listen().map(Message::Keyboard);
        if self.debounce_deadline.is_some() || self.toast.is_some() {
            let tick = time::every(Duration::from_millis(50)).map(Message::Tick);
            Subscription::batch([kb, tick])
        } else {
            kb
        }
    }

    /// Root Libadwaita + Material 3 split-view shell.
    pub fn view(&self) -> Element<'_, Message> {
        let p = self.palette();

        let sidebar = self.view_sidebar(p);
        let header = self.view_header(p);

        let page_body: Element<'_, Message> = match self.active_page {
            Page::Layout => pages::layout::view(self, p),
            Page::Snappy => pages::snappy::view(self, p),
            Page::Appearance => pages::appearance::view(self, p),
            Page::Launcher => pages::launcher::view(self, p),
            Page::Pinned => pages::pinned::view(self, p),
        };

        let clamped = container(
            container(page_body)
                .max_width(720.0)
                .width(Length::Fill)
                .padding(Padding::from([18, 26])),
        )
        .center_x(Length::Fill);

        let content_scroll = scrollable(clamped)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |t, s| scrollable_style(p)(t, s));

        let right_pane = column![
            header,
            container(space().height(1).width(Length::Fill)).style(move |_| divider_line(p)),
            content_scroll,
        ]
        .width(Length::Fill)
        .height(Length::Fill);

        let split = row![
            sidebar,
            container(space().width(1).height(Length::Fill)).style(move |_| divider_line(p)),
            right_pane,
        ]
        .width(Length::Fill)
        .height(Length::Fill);

        container(split)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| window_frame(p))
            .into()
    }

    fn view_sidebar(&self, p: Palette) -> Element<'_, Message> {
        let brand = row![
            container(UiIcon::Bolt.view(18.0, p.on_primary))
                .padding(8)
                .style(move |_| badge_pill(p.primary, p.primary, p.on_primary)),
            column![
                text("Snappy Dock").size(15).color(p.text),
                text(format!("v{}", env!("CARGO_PKG_VERSION")))
                    .size(11)
                    .color(p.text_muted),
            ]
            .spacing(1),
        ]
        .spacing(10)
        .align_y(Alignment::Center);

        let brand_drag = mouse_area(
            container(brand)
                .padding(Padding::from([16, 16]))
                .width(Length::Fill),
        )
        .on_press(Message::DragWindow);

        let mut nav_col = column![].spacing(4).padding(Padding::from([8, 10]));
        for &page in Page::ALL {
            let active = self.active_page == page;
            let icon_col = if active {
                p.on_secondary_container
            } else {
                p.text_secondary
            };
            let label_col = if active {
                p.on_secondary_container
            } else {
                p.text
            };
            let row_content = row![
                page.icon().view(16.0, icon_col),
                text(page.title()).size(13).color(label_col).width(Length::Fill),
                text(page.shortcut()).size(10).color(p.text_muted),
            ]
            .spacing(10)
            .align_y(Alignment::Center);

            let btn = button(row_content)
                .width(Length::Fill)
                .padding(Padding::from([9, 12]))
                .on_press(Message::SelectPage(page))
                .style(move |t, s| nav_pill(p, active)(t, s));
            nav_col = nav_col.push(btn);
        }

        let dock_card = self.view_dock_status_card(p);

        let theme_label = if self.dark_mode {
            "Light Mode"
        } else {
            "Dark Mode"
        };
        let theme_icon = if self.dark_mode {
            UiIcon::Sun
        } else {
            UiIcon::Moon
        };
        let theme_btn = button(
            row![
                theme_icon.view(15.0, p.text_secondary),
                text(theme_label).size(12).color(p.text_secondary),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding(Padding::from([8, 12]))
        .on_press(Message::ToggleDarkMode)
        .style(move |t, s| tonal_pill_button(p)(t, s));

        let footer = column![dock_card, theme_btn]
            .spacing(8)
            .padding(Padding::from([12, 12]));

        container(
            column![
                brand_drag,
                nav_col,
                space().height(Length::Fill),
                footer,
            ]
            .height(Length::Fill),
        )
        .width(Length::Fixed(232.0))
        .height(Length::Fill)
        .style(move |_| sidebar_container(p))
        .into()
    }

    fn view_dock_status_card(&self, p: Palette) -> Element<'_, Message> {
        let (dot_col, status_title, status_sub, action_btn) = match &self.dock_status {
            DockStatus::Running(detail) => {
                let short_detail = detail
                    .strip_prefix("running ")
                    .unwrap_or(detail.as_str())
                    .trim_matches(|c| c == '(' || c == ')');
                (
                    p.success,
                    "Dock Running",
                    short_detail.to_string(),
                    button(
                        row![
                            UiIcon::Refresh.view(12.0, p.text),
                            text("Reload").size(11).color(p.text),
                        ]
                        .spacing(5)
                        .align_y(Alignment::Center),
                    )
                    .padding(Padding::from([5, 10]))
                    .on_press(Message::ReloadDock)
                    .style(move |t, s| tonal_pill_button(p)(t, s)),
                )
            }
            DockStatus::NotRunning => (
                p.text_muted,
                "Dock Stopped",
                "Changes save to config.ini".to_string(),
                button(
                    row![
                        UiIcon::Play.view(11.0, p.on_primary),
                        text("Start").size(11).color(p.on_primary),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                )
                .padding(Padding::from([5, 10]))
                .on_press(Message::StartDock)
                .style(move |t, s| primary_pill_button(p, false)(t, s)),
            ),
            DockStatus::Error(err) => (
                p.warning,
                "IPC Warning",
                err.clone(),
                button(text("Retry").size(11).color(p.text))
                    .padding(Padding::from([5, 10]))
                    .on_press(Message::RefreshStatus)
                    .style(move |t, s| tonal_pill_button(p)(t, s)),
            ),
        };

        let dot = container(space().width(8).height(8)).style(move |_| badge_pill(dot_col, dot_col, dot_col));

        container(
            column![
                row![dot, text(status_title).size(12).color(p.text).width(Length::Fill), action_btn]
                    .spacing(8)
                    .align_y(Alignment::Center),
                text(status_sub).size(10).color(p.text_muted),
            ]
            .spacing(6),
        )
        .padding(Padding::from([10, 12]))
        .width(Length::Fill)
        .style(move |_| inset_card(p))
        .into()
    }

    fn view_header(&self, p: Palette) -> Element<'_, Message> {
        let title_block = mouse_area(
            column![
                text(self.active_page.title()).size(17).color(p.text),
                text(self.active_page.subtitle())
                    .size(11.5)
                    .color(p.text_muted),
            ]
            .spacing(2)
            .width(Length::Fill),
        )
        .on_press(Message::DragWindow);

        let live_ctrl = row![
            text("Live").size(12).color(p.text_secondary),
            iced::widget::toggler(self.live_apply)
                .size(18.0)
                .on_toggle(Message::ToggleLiveApply)
                .style(move |t, s| toggler_style(p)(t, s)),
        ]
        .spacing(7)
        .align_y(Alignment::Center);

        let can_revert = self.differs_from_session_start();
        let mut revert_btn = button(
            row![
                UiIcon::Revert.view(13.0, if can_revert { p.text } else { p.text_muted }),
                text("Revert")
                    .size(12)
                    .color(if can_revert { p.text } else { p.text_muted }),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        )
        .padding(Padding::from([7, 12]))
        .style(move |t, s| tonal_pill_button(p)(t, s));
        if can_revert {
            revert_btn = revert_btn.on_press(Message::RevertSession);
        }

        let reset_btn = button(
            row![
                UiIcon::Reset.view(13.0, p.text_secondary),
                text("Reset").size(12).color(p.text_secondary),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        )
        .padding(Padding::from([7, 12]))
        .on_press(Message::ResetDefaults)
        .style(move |t, s| tonal_pill_button(p)(t, s));

        let (apply_label, soft_disabled) = if let Some(ref toast) = self.toast {
            (toast.message.as_str(), false)
        } else if self.has_unsaved_changes() {
            ("Apply", false)
        } else {
            ("Saved", true)
        };
        let apply_fg = if soft_disabled { p.text_muted } else { p.on_primary };
        let apply_btn = button(
            row![
                UiIcon::Check.view(13.0, apply_fg),
                text(apply_label).size(12).color(apply_fg),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .padding(Padding::from([7, 15]))
        .on_press(Message::ApplyNow)
        .style(move |t, s| primary_pill_button(p, soft_disabled)(t, s));

        let close_btn = button(
            container(UiIcon::Close.view(14.0, p.text_secondary))
                .align_x(iced::alignment::Horizontal::Center)
                .align_y(Vertical::Center),
        )
        .padding(Padding::from([7, 9]))
        .on_press(Message::CloseWindow)
        .style(move |t, s| close_button(p)(t, s));

        let actions = row![live_ctrl, revert_btn, reset_btn, apply_btn, close_btn]
            .spacing(8)
            .align_y(Alignment::Center);

        container(
            row![title_block, actions]
                .spacing(12)
                .align_y(Alignment::Center)
                .width(Length::Fill),
        )
        .padding(Padding::from([12, 18]))
        .width(Length::Fill)
        .style(move |_| header_container(p))
        .into()
    }
}

fn query_dock_status() -> DockStatus {
    match send_control_command(ControlCommand::Status) {
        Ok(reply) => DockStatus::Running(reply),
        Err(err) if err.is_not_running() => DockStatus::NotRunning,
        Err(err) => DockStatus::Error(err.to_string()),
    }
}

fn launch_snappy_dock_detached() -> Result<(), String> {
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

fn build_theme_picker_list(cfg: &DockConfig) -> Vec<String> {
    let mut list = vec!["default".to_string()];
    let installed = list_installed_icon_themes();
    for theme in installed {
        if !list.iter().any(|existing| existing.eq_ignore_ascii_case(&theme)) {
            list.push(theme);
        }
    }
    let current = cfg.icon_theme.trim();
    if !current.is_empty()
        && !list.iter().any(|existing| existing.eq_ignore_ascii_case(current))
    {
        list.push(current.to_string());
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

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

        let mut app = SettingsApp::for_test(custom.clone(), pinned.clone());
        assert!(!app.differs_from_session_start());
        assert!(!app.has_unsaved_changes());

        let _ = app.update(Message::SetIconSize(36));
        let _ = app.update(Message::PinApp("kitty".to_string()));
        assert_eq!(app.config.icon_size, 36);
        assert_eq!(app.pinned.len(), 2);
        assert!(app.differs_from_session_start());

        let _ = app.update(Message::ResetDefaults);
        assert_eq!(app.config.icon_size, DockConfig::default().icon_size);
        assert_eq!(app.pinned.len(), 2);

        let _ = app.update(Message::RevertSession);
        assert_eq!(app.config, custom);
        assert_eq!(app.pinned, pinned);
        assert!(!app.differs_from_session_start());
    }

    #[test]
    fn color_input_validation_tracks_partial_and_valid_hex() {
        let mut app = SettingsApp::for_test(DockConfig::default(), Vec::new());

        let _ = app.update(Message::ColorHexEdited(ColorField::Accent, "#12".to_string()));
        assert!(app.invalid_colors.contains(&ColorField::Accent));
        assert_eq!(app.config.theme.accent, DockConfig::default().theme.accent);

        let _ = app.update(Message::ColorHexEdited(
            ColorField::Accent,
            "#00FFF9CC".to_string(),
        ));
        assert!(!app.invalid_colors.contains(&ColorField::Accent));
        assert_eq!(
            app.config.theme.accent,
            Color::from_rgba(0x00, 0xff, 0xf9, 0xcc)
        );
    }

    #[test]
    fn alt_number_switches_pages_and_bare_digits_do_not() {
        let mut app = SettingsApp::for_test(DockConfig::default(), Vec::new());
        assert_eq!(app.active_page, Page::Layout);

        let _ = app.update(Message::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Character("3".into()),
            modified_key: keyboard::Key::Character("3".into()),
            physical_key: keyboard::key::Physical::Code(keyboard::key::Code::Digit3),
            location: keyboard::Location::Standard,
            modifiers: keyboard::Modifiers::empty(),
            text: Some("3".into()),
            repeat: false,
        }));
        assert_eq!(app.active_page, Page::Layout);

        let _ = app.update(Message::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Character("3".into()),
            modified_key: keyboard::Key::Character("3".into()),
            physical_key: keyboard::key::Physical::Code(keyboard::key::Code::Digit3),
            location: keyboard::Location::Standard,
            modifiers: keyboard::Modifiers::ALT,
            text: None,
            repeat: false,
        }));
        assert_eq!(app.active_page, Page::Appearance);
    }
}
