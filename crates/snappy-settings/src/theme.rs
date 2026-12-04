//! Libadwaita + Material 3 hybrid color tokens and custom widget styles for `snappy-settings`.

use iced::border::{self, Radius};
use iced::overlay::menu;
use iced::widget::{button, container, pick_list, scrollable, slider, text_input, toggler};
use iced::{Background, Border, Color, Shadow, Theme, Vector};

/// Semantic Libadwaita + Material 3 color palette for Light and Dark appearance modes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub bg: Color,
    pub sidebar_bg: Color,
    pub header_bg: Color,
    pub surface: Color,
    pub surface_high: Color,
    pub surface_highest: Color,
    pub primary: Color,
    pub on_primary: Color,
    pub primary_container: Color,
    pub on_primary_container: Color,
    pub secondary_container: Color,
    pub on_secondary_container: Color,
    pub outline: Color,
    pub outline_variant: Color,
    pub text: Color,
    pub text_secondary: Color,
    pub text_muted: Color,
    pub warning: Color,
    pub warning_bg: Color,
    pub info: Color,
    pub info_bg: Color,
    pub success: Color,
    pub success_bg: Color,
    pub danger: Color,
    pub danger_bg: Color,
}

impl Palette {
    /// Material 3 + Adwaita charcoal-lavender dark palette.
    pub const DARK: Self = Self {
        bg: Color::from_rgb(0.078, 0.075, 0.098),              // #141319
        sidebar_bg: Color::from_rgb(0.098, 0.094, 0.122),      // #19181F
        header_bg: Color::from_rgb(0.090, 0.086, 0.114),       // #17161D
        surface: Color::from_rgb(0.133, 0.125, 0.161),         // #222029
        surface_high: Color::from_rgb(0.169, 0.161, 0.204),    // #2B2934
        surface_highest: Color::from_rgb(0.212, 0.204, 0.251), // #363440
        primary: Color::from_rgb(0.796, 0.694, 0.996),         // #CBB1FE
        on_primary: Color::from_rgb(0.118, 0.090, 0.184),      // #1E172F
        primary_container: Color::from_rgb(0.298, 0.220, 0.514),
        on_primary_container: Color::from_rgb(0.918, 0.871, 1.0),
        secondary_container: Color::from_rgb(0.278, 0.251, 0.349), // #474059
        on_secondary_container: Color::from_rgb(0.922, 0.890, 0.988),
        outline: Color::from_rgb(0.353, 0.333, 0.392),
        outline_variant: Color::from_rgb(0.224, 0.212, 0.259), // #393642
        text: Color::from_rgb(0.910, 0.894, 0.937),            // #E8E4EF
        text_secondary: Color::from_rgb(0.745, 0.725, 0.788),
        text_muted: Color::from_rgb(0.553, 0.533, 0.596),
        warning: Color::from_rgb(1.0, 0.745, 0.369),
        warning_bg: Color::from_rgba(1.0, 0.72, 0.30, 0.13),
        info: Color::from_rgb(0.580, 0.780, 1.0),
        info_bg: Color::from_rgba(0.58, 0.78, 1.0, 0.12),
        success: Color::from_rgb(0.620, 0.875, 0.678),
        success_bg: Color::from_rgba(0.62, 0.875, 0.678, 0.14),
        danger: Color::from_rgb(0.961, 0.671, 0.671),
        danger_bg: Color::from_rgba(0.95, 0.45, 0.45, 0.16),
    };

    /// Clean Adwaita + Material 3 alabaster-violet light palette.
    pub const LIGHT: Self = Self {
        bg: Color::from_rgb(0.969, 0.965, 0.984),              // #F7F6FB
        sidebar_bg: Color::from_rgb(0.949, 0.941, 0.973),      // #F2F0F8
        header_bg: Color::from_rgb(0.957, 0.953, 0.976),       // #F4F3F9
        surface: Color::from_rgb(1.0, 1.0, 1.0),               // #FFFFFF
        surface_high: Color::from_rgb(0.937, 0.925, 0.965),    // #EFEBF6
        surface_highest: Color::from_rgb(0.898, 0.882, 0.937), // #E5E1EF
        primary: Color::from_rgb(0.404, 0.314, 0.643),         // #6750A4
        on_primary: Color::WHITE,
        primary_container: Color::from_rgb(0.918, 0.867, 1.0),
        on_primary_container: Color::from_rgb(0.129, 0.0, 0.365),
        secondary_container: Color::from_rgb(0.910, 0.871, 0.973), // #E8DEF8
        on_secondary_container: Color::from_rgb(0.114, 0.098, 0.169),
        outline: Color::from_rgb(0.475, 0.455, 0.494),
        outline_variant: Color::from_rgb(0.847, 0.827, 0.878), // #D8D3E0
        text: Color::from_rgb(0.114, 0.106, 0.129),            // #1D1B21
        text_secondary: Color::from_rgb(0.294, 0.278, 0.329),
        text_muted: Color::from_rgb(0.471, 0.451, 0.506),
        warning: Color::from_rgb(0.761, 0.345, 0.0),
        warning_bg: Color::from_rgba(0.90, 0.40, 0.0, 0.10),
        info: Color::from_rgb(0.145, 0.388, 0.722),
        info_bg: Color::from_rgba(0.145, 0.388, 0.722, 0.10),
        success: Color::from_rgb(0.165, 0.502, 0.251),
        success_bg: Color::from_rgba(0.165, 0.502, 0.251, 0.12),
        danger: Color::from_rgb(0.702, 0.149, 0.118),
        danger_bg: Color::from_rgba(0.702, 0.149, 0.118, 0.12),
    };

    /// Selects the active palette for dark or light mode.
    pub const fn for_dark_mode(dark: bool) -> Self {
        if dark { Self::DARK } else { Self::LIGHT }
    }
}

/// Converts a `snappy_core::color::Color` into an `iced::Color`.
pub fn to_iced_color(c: snappy_core::color::Color) -> Color {
    Color::from_rgba8(c.r, c.g, c.b, f32::from(c.a) / 255.0)
}

/// Builds the custom `iced::Theme` matching the active Light or Dark palette.
pub fn build_iced_theme(dark: bool) -> Theme {
    let p = Palette::for_dark_mode(dark);
    Theme::custom(
        if dark {
            "Snappy Settings Dark"
        } else {
            "Snappy Settings Light"
        },
        iced::theme::Palette {
            background: p.bg,
            text: p.text,
            primary: p.primary,
            success: p.success,
            warning: p.warning,
            danger: p.danger,
        },
    )
}

pub fn window_frame(p: Palette) -> container::Style {
    container::Style {
        background: Some(Background::Color(p.bg)),
        border: Border {
            color: p.outline_variant,
            width: 1.0,
            radius: Radius::from(0.0),
        },
        text_color: Some(p.text),
        ..Default::default()
    }
}

pub fn sidebar_container(p: Palette) -> container::Style {
    container::Style {
        background: Some(Background::Color(p.sidebar_bg)),
        border: Border {
            color: p.outline_variant,
            width: 0.0,
            radius: Radius::from(0.0),
        },
        text_color: Some(p.text),
        ..Default::default()
    }
}

pub fn header_container(p: Palette) -> container::Style {
    container::Style {
        background: Some(Background::Color(p.header_bg)),
        text_color: Some(p.text),
        ..Default::default()
    }
}

pub fn pref_card(p: Palette) -> container::Style {
    container::Style {
        background: Some(Background::Color(p.surface)),
        border: Border {
            color: p.outline_variant,
            width: 1.0,
            radius: Radius::from(14.0),
        },
        text_color: Some(p.text),
        ..Default::default()
    }
}

pub fn inset_card(p: Palette) -> container::Style {
    container::Style {
        background: Some(Background::Color(p.surface_high)),
        border: Border {
            color: p.outline_variant,
            width: 1.0,
            radius: Radius::from(12.0),
        },
        text_color: Some(p.text),
        ..Default::default()
    }
}

pub fn divider_line(p: Palette) -> container::Style {
    container::Style {
        background: Some(Background::Color(p.outline_variant)),
        ..Default::default()
    }
}

pub fn badge_pill(bg: Color, border_color: Color, text_color: Color) -> container::Style {
    container::Style {
        background: Some(Background::Color(bg)),
        border: Border {
            color: border_color,
            width: 1.0,
            radius: Radius::from(999.0),
        },
        text_color: Some(text_color),
        ..Default::default()
    }
}

pub fn warning_banner(p: Palette) -> container::Style {
    container::Style {
        background: Some(Background::Color(p.warning_bg)),
        border: Border {
            color: Color {
                a: 0.35,
                ..p.warning
            },
            width: 1.0,
            radius: Radius::from(10.0),
        },
        text_color: Some(p.warning),
        ..Default::default()
    }
}

pub fn info_banner(p: Palette) -> container::Style {
    container::Style {
        background: Some(Background::Color(p.info_bg)),
        border: Border {
            color: Color { a: 0.30, ..p.info },
            width: 1.0,
            radius: Radius::from(10.0),
        },
        text_color: Some(p.info),
        ..Default::default()
    }
}

pub fn nav_pill(p: Palette, active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let (bg, fg, border_col) = if active {
            let bg = match status {
                button::Status::Hovered => Color {
                    a: 0.92,
                    ..p.secondary_container
                },
                _ => p.secondary_container,
            };
            (Some(Background::Color(bg)), p.on_secondary_container, Color::TRANSPARENT)
        } else {
            let bg = match status {
                button::Status::Hovered => Some(Background::Color(p.surface_high)),
                button::Status::Pressed => Some(Background::Color(p.surface_highest)),
                _ => None,
            };
            (bg, p.text_secondary, Color::TRANSPARENT)
        };
        button::Style {
            background: bg,
            text_color: fg,
            border: Border {
                color: border_col,
                width: 0.0,
                radius: Radius::from(999.0),
            },
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

pub fn primary_pill_button(
    p: Palette,
    disabled_soft: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let (bg, fg) = if disabled_soft {
            (p.surface_high, p.text_muted)
        } else {
            match status {
                button::Status::Hovered => (
                    Color {
                        r: (p.primary.r * 1.05).min(1.0),
                        g: (p.primary.g * 1.05).min(1.0),
                        b: (p.primary.b * 1.05).min(1.0),
                        a: 0.92,
                    },
                    p.on_primary,
                ),
                button::Status::Pressed => (p.primary_container, p.on_primary_container),
                button::Status::Disabled => (p.surface_high, p.text_muted),
                button::Status::Active => (p.primary, p.on_primary),
            }
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: fg,
            border: Border {
                radius: Radius::from(999.0),
                width: 0.0,
                color: Color::TRANSPARENT,
            },
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

pub fn tonal_pill_button(p: Palette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let bg = match status {
            button::Status::Hovered => p.surface_highest,
            button::Status::Pressed => p.secondary_container,
            _ => p.surface_high,
        };
        let fg = match status {
            button::Status::Disabled => p.text_muted,
            button::Status::Pressed => p.on_secondary_container,
            _ => p.text,
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: fg,
            border: Border {
                color: p.outline_variant,
                width: 1.0,
                radius: Radius::from(999.0),
            },
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

pub fn close_button(p: Palette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let (bg, fg) = match status {
            button::Status::Hovered | button::Status::Pressed => (Some(Background::Color(p.danger_bg)), p.danger),
            _ => (Some(Background::Color(p.surface_high)), p.text_secondary),
        };
        button::Style {
            background: bg,
            text_color: fg,
            border: Border {
                radius: Radius::from(999.0),
                width: 1.0,
                color: p.outline_variant,
            },
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

pub fn danger_ghost_button(p: Palette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let (bg, fg) = match status {
            button::Status::Hovered | button::Status::Pressed => {
                (Some(Background::Color(p.danger_bg)), p.danger)
            }
            _ => (Some(Background::Color(p.surface_high)), p.text_secondary),
        };
        button::Style {
            background: bg,
            text_color: fg,
            border: Border {
                radius: Radius::from(8.0),
                width: 1.0,
                color: p.outline_variant,
            },
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

pub fn segmented_button(
    p: Palette,
    active: bool,
    is_first: bool,
    is_last: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let (bg, fg, border_col) = if active {
            (
                p.secondary_container,
                p.on_secondary_container,
                Color {
                    a: 0.55,
                    ..p.primary
                },
            )
        } else {
            let bg = match status {
                button::Status::Hovered => p.surface_highest,
                button::Status::Pressed => p.secondary_container,
                _ => p.surface_high,
            };
            (bg, p.text_secondary, p.outline_variant)
        };
        let r = 9.0;
        let radius = Radius {
            top_left: if is_first { r } else { 3.0 },
            bottom_left: if is_first { r } else { 3.0 },
            top_right: if is_last { r } else { 3.0 },
            bottom_right: if is_last { r } else { 3.0 },
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: fg,
            border: Border {
                color: border_col,
                width: 1.0,
                radius,
            },
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

pub fn chip_button(p: Palette, selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let (bg, fg, border_col) = if selected {
            (p.primary_container, p.on_primary_container, p.primary)
        } else {
            let bg = match status {
                button::Status::Hovered => p.surface_highest,
                _ => p.surface_high,
            };
            (bg, p.text_secondary, p.outline_variant)
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: fg,
            border: Border {
                color: border_col,
                width: 1.0,
                radius: Radius::from(999.0),
            },
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

pub fn preset_card_button(
    p: Palette,
    selected: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let bg = match status {
            button::Status::Hovered => p.surface_highest,
            _ if selected => p.secondary_container,
            _ => p.surface_high,
        };
        let border_col = if selected {
            p.primary
        } else {
            match status {
                button::Status::Hovered => p.outline,
                _ => p.outline_variant,
            }
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: if selected {
                p.on_secondary_container
            } else {
                p.text
            },
            border: Border {
                color: border_col,
                width: if selected { 1.5 } else { 1.0 },
                radius: Radius::from(12.0),
            },
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

pub fn slider_style(
    p: Palette,
    enabled: bool,
) -> impl Fn(&Theme, slider::Status) -> slider::Style {
    move |_theme, status| {
        let active_col = if !enabled {
            p.outline
        } else {
            match status {
                slider::Status::Hovered | slider::Status::Dragged => p.primary,
                slider::Status::Active => Color { a: 0.88, ..p.primary },
            }
        };
        let handle_col = if enabled { p.primary } else { p.text_muted };
        slider::Style {
            rail: slider::Rail {
                backgrounds: (
                    Background::Color(active_col),
                    Background::Color(p.surface_highest),
                ),
                width: 5.0,
                border: Border {
                    radius: Radius::from(3.0),
                    width: 0.0,
                    color: Color::TRANSPARENT,
                },
            },
            handle: slider::Handle {
                shape: slider::HandleShape::Circle { radius: 8.0 },
                background: Background::Color(handle_col),
                border_width: 2.0,
                border_color: p.surface,
            },
        }
    }
}

pub fn toggler_style(p: Palette) -> impl Fn(&Theme, toggler::Status) -> toggler::Style {
    move |_theme, status| {
        let (bg, fg, border_col) = match status {
            toggler::Status::Active { is_toggled: true }
            | toggler::Status::Hovered { is_toggled: true } => (p.primary, p.on_primary, p.primary),
            toggler::Status::Active { is_toggled: false }
            | toggler::Status::Hovered { is_toggled: false } => {
                (p.surface_highest, p.text_secondary, p.outline)
            }
            toggler::Status::Disabled { is_toggled: true } => {
                (p.surface_highest, p.text_muted, p.outline_variant)
            }
            toggler::Status::Disabled { is_toggled: false } => {
                (p.surface_high, p.text_muted, p.outline_variant)
            }
        };
        toggler::Style {
            background: Background::Color(bg),
            background_border_width: 1.0,
            background_border_color: border_col,
            foreground: Background::Color(fg),
            foreground_border_width: 0.0,
            foreground_border_color: Color::TRANSPARENT,
            text_color: Some(p.text),
            border_radius: None,
            padding_ratio: 0.14,
        }
    }
}

pub fn text_input_style(
    p: Palette,
    invalid: bool,
) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    move |_theme, status| {
        let border_col = if invalid {
            p.danger
        } else {
            match status {
                text_input::Status::Focused { .. } => p.primary,
                text_input::Status::Hovered => p.outline,
                _ => p.outline_variant,
            }
        };
        let border_w = if invalid || matches!(status, text_input::Status::Focused { .. }) {
            1.5
        } else {
            1.0
        };
        text_input::Style {
            background: Background::Color(p.surface_high),
            border: Border {
                color: border_col,
                width: border_w,
                radius: Radius::from(10.0),
            },
            icon: p.text_muted,
            placeholder: p.text_muted,
            value: p.text,
            selection: Color {
                a: 0.35,
                ..p.primary
            },
        }
    }
}

pub fn pick_list_style(p: Palette) -> impl Fn(&Theme, pick_list::Status) -> pick_list::Style {
    move |_theme, status| {
        let border_col = match status {
            pick_list::Status::Hovered | pick_list::Status::Opened { .. } => p.primary,
            pick_list::Status::Active => p.outline_variant,
        };
        pick_list::Style {
            text_color: p.text,
            placeholder_color: p.text_muted,
            handle_color: p.text_secondary,
            background: Background::Color(p.surface_high),
            border: Border {
                color: border_col,
                width: 1.0,
                radius: Radius::from(10.0),
            },
        }
    }
}

pub fn pick_list_menu_style(p: Palette) -> impl Fn(&Theme) -> menu::Style {
    move |_theme| menu::Style {
        background: Background::Color(p.surface),
        border: Border {
            color: p.outline_variant,
            width: 1.0,
            radius: Radius::from(10.0),
        },
        text_color: p.text,
        selected_text_color: p.on_secondary_container,
        selected_background: Background::Color(p.secondary_container),
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.25),
            offset: Vector::new(0.0, 4.0),
            blur_radius: 12.0,
        },
    }
}

pub fn scrollable_style(p: Palette) -> impl Fn(&Theme, scrollable::Status) -> scrollable::Style {
    move |_theme, status| {
        let scroller_col = match status {
            scrollable::Status::Hovered {
                is_vertical_scrollbar_hovered: true,
                ..
            }
            | scrollable::Status::Dragged {
                is_vertical_scrollbar_dragged: true,
                ..
            } => p.outline,
            _ => p.outline_variant,
        };
        let rail = scrollable::Rail {
            background: None,
            border: border::rounded(4),
            scroller: scrollable::Scroller {
                background: Background::Color(scroller_col),
                border: border::rounded(4),
            },
        };
        scrollable::Style {
            container: container::Style::default(),
            vertical_rail: rail,
            horizontal_rail: rail,
            gap: None,
            auto_scroll: scrollable::AutoScroll {
                background: Background::Color(p.surface),
                border: Border {
                    color: p.outline_variant,
                    width: 1.0,
                    radius: Radius::from(999.0),
                },
                shadow: Shadow::default(),
                icon: p.text,
            },
        }
    }
}
