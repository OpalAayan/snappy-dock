//! Navigation page metadata, color field descriptors, and the 5 settings pages.

pub mod appearance;
pub mod launcher;
pub mod layout;
pub mod pinned;
pub mod snappy;

use snappy_core::color::Color;
use snappy_core::config::ThemeConfig;

use crate::icons::UiIcon;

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
            Self::Snappy => "Magnification curve, hover physics, spacing, and contraction delay",
            Self::Appearance => "Theme presets, icons, typography, and custom dock/menu colors",
            Self::Launcher => "App launcher button, hover highlights, workspaces, and compositor IPC",
            Self::Pinned => "Manage pinned order, add installed apps, and set icon overrides",
        }
    }

    /// Symbolic SVG icon for the sidebar navigation item.
    pub const fn icon(self) -> UiIcon {
        match self {
            Self::Layout => UiIcon::Layout,
            Self::Snappy => UiIcon::Motion,
            Self::Appearance => UiIcon::Palette,
            Self::Launcher => UiIcon::Launcher,
            Self::Pinned => UiIcon::Pin,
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
