//! Page 3: Live Theme Preview, 10 Presets, Icons, Typography, and Custom RGBA Colors.

use iced::border::Radius;
use iced::widget::{button, canvas, column, container, pick_list, row, slider, space, text, text_input};
use iced::{Alignment, Background, Border, Color as IcedColor, Element, Length, Padding};
use snappy_core::color::Color;
use snappy_core::config::FontWeight;

use crate::app::{Message, SettingsApp};
use crate::pages::{ColorChannel, ColorField};
use crate::presets::PRESETS;
use crate::preview::ThemePreviewCanvas;
use crate::theme::{
    Palette, inset_card, pick_list_menu_style, pick_list_style, preset_card_button, slider_style,
    text_input_style, to_iced_color, tonal_pill_button,
};
use crate::widgets::{
    action_row, pref_group, segmented_row, slider_row_u32, text_row,
};

/// Renders the Appearance & Theme settings page.
pub fn view<'a>(app: &'a SettingsApp, p: Palette) -> Element<'a, Message> {
    let cfg = &app.config;

    // 1. Live Dock + Context Menu Preview
    let preview_group = pref_group(
        p,
        "Live Dock & Menu Preview",
        "Updates immediately as you switch presets, radii, borders, or custom RGBA colors.",
        vec![
            container(
                canvas(ThemePreviewCanvas { palette: p, cfg })
                    .width(Length::Fill)
                    .height(Length::Fixed(152.0)),
            )
            .width(Length::Fill)
            .into(),
        ],
    );

    // 2. 10 Curated Presets (2 rows × 5 columns)
    let mut row_top = row![].spacing(8).width(Length::Fill);
    let mut row_bottom = row![].spacing(8).width(Length::Fill);
    for (idx, preset) in PRESETS.iter().enumerate() {
        let selected = preset.matches(&cfg.theme);
        let swatch_bg = Color::parse(preset.swatch_bg)
            .map(to_iced_color)
            .unwrap_or(p.surface_high);
        let swatch_accent = Color::parse(preset.swatch_accent)
            .map(to_iced_color)
            .unwrap_or(p.primary);

        let swatch_badge = container(
            container(space().width(10).height(10)).style(move |_| container::Style {
                background: Some(Background::Color(swatch_accent)),
                border: Border {
                    radius: Radius::from(5.0),
                    width: 0.0,
                    color: IcedColor::TRANSPARENT,
                },
                ..Default::default()
            }),
        )
        .padding(7)
        .style(move |_| container::Style {
            background: Some(Background::Color(swatch_bg)),
            border: Border {
                color: p.outline_variant,
                width: 1.0,
                radius: Radius::from(12.0),
            },
            ..Default::default()
        });

        let card_btn = button(
            column![
                swatch_badge,
                text(preset.name)
                    .size(11.5)
                    .color(if selected { p.on_secondary_container } else { p.text }),
            ]
            .spacing(6)
            .align_x(Alignment::Center)
            .width(Length::Fill),
        )
        .width(Length::FillPortion(1))
        .padding(Padding::from([10, 6]))
        .on_press(Message::ApplyPreset(idx))
        .style(move |t, s| preset_card_button(p, selected)(t, s));

        if idx < 5 {
            row_top = row_top.push(card_btn);
        } else {
            row_bottom = row_bottom.push(card_btn);
        }
    }

    let presets_group = pref_group(
        p,
        "Theme Presets",
        "One-click color schemes covering both the dock bar and context menus.",
        vec![column![row_top, row_bottom].spacing(8).width(Length::Fill).into()],
    );

    // 3. Icons & Typography
    let selected_theme = if cfg.icon_theme.trim().is_empty() {
        Some("default".to_string())
    } else {
        Some(cfg.icon_theme.clone())
    };
    let theme_picker = row![
        pick_list(
            app.icon_themes.as_slice(),
            selected_theme,
            Message::SelectIconTheme,
        )
        .width(Length::Fixed(180.0))
        .padding(Padding::from([7, 11]))
        .text_size(13)
        .style(move |t, s| pick_list_style(p)(t, s))
        .menu_style(move |t| pick_list_menu_style(p)(t)),
        text_input("custom theme", &cfg.icon_theme)
            .on_input(Message::SetIconThemeCustom)
            .padding(Padding::from([7, 11]))
            .size(13)
            .width(Length::Fixed(130.0))
            .style(move |t, s| text_input_style(p, false)(t, s)),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let icons_font_group = pref_group(
        p,
        "Icons & Typography",
        "Configure icon rasterization size, XDG icon theme, and text rendering font.",
        vec![
            slider_row_u32(
                p,
                "Icon Size",
                "Resting app icon size in logical pixels",
                16..=128,
                2,
                cfg.icon_size.clamp(16, 128),
                format!("{} px", cfg.icon_size),
                true,
                Message::SetIconSize,
            ),
            action_row(
                p,
                "Icon Theme",
                "Select an installed theme or type a custom theme name",
                theme_picker,
            ),
            text_row(
                p,
                "Fallback Icon",
                "Icon name when no app icon matches",
                "application-x-executable",
                &cfg.icon_fallback,
                false,
                220.0,
                Message::SetIconFallback,
            ),
            text_row(
                p,
                "Font Family",
                "Font used for tooltips, menus, and Nerd Font glyphs",
                "Sans",
                &cfg.font_family,
                false,
                220.0,
                Message::SetFontFamily,
            ),
            segmented_row(
                p,
                "Font Weight",
                "Weight used across tooltips and context menus",
                &[
                    ("Light", FontWeight::Light),
                    ("Normal", FontWeight::Normal),
                    ("Medium", FontWeight::Medium),
                    ("Semi", FontWeight::SemiBold),
                    ("Bold", FontWeight::Bold),
                ],
                cfg.font_weight,
                Message::SetFontWeight,
            ),
        ],
    );

    // 4. Pill Geometry + Collapsible Custom RGBA Color Editor
    let toggle_label = if app.show_custom_colors {
        "Hide Color Table"
    } else {
        "Edit 14 Custom Colors"
    };

    let mut theme_rows = vec![
        slider_row_u32(
            p,
            "Border Width",
            "Dock outline stroke width",
            0..=6,
            1,
            cfg.theme.border_width.min(6),
            format!("{} px", cfg.theme.border_width),
            true,
            Message::SetBorderWidth,
        ),
        slider_row_u32(
            p,
            "Corner Radius",
            "Rounded corner radius of the dock pill",
            0..=32,
            1,
            cfg.theme.radius.min(32),
            format!("{} px", cfg.theme.radius),
            true,
            Message::SetRadius,
        ),
        action_row(
            p,
            "Custom RGBA Colors",
            "Click any color swatch to adjust R, G, B, Alpha sliders or paste #RRGGBBAA / rgba()",
            button(text(toggle_label).size(12).color(p.text))
                .padding(Padding::from([7, 14]))
                .on_press(Message::ToggleCustomColors)
                .style(move |t, s| tonal_pill_button(p)(t, s)),
        ),
    ];

    if app.show_custom_colors {
        theme_rows.push(
            text("Dock Bar Colors")
                .size(12)
                .color(p.primary)
                .into(),
        );
        for &field in ColorField::DOCK_FIELDS {
            theme_rows.push(color_field_row(app, p, field));
        }
        theme_rows.push(
            text("Context Menu & Tooltip Colors")
                .size(12)
                .color(p.primary)
                .into(),
        );
        for &field in ColorField::MENU_FIELDS {
            theme_rows.push(color_field_row(app, p, field));
        }
    }

    let colors_group = pref_group(
        p,
        "Shape & Custom Palette",
        "Fine-tune pill geometry or override individual dock and menu RGBA values.",
        theme_rows,
    );

    column![preview_group, presets_group, icons_font_group, colors_group]
        .spacing(20)
        .width(Length::Fill)
        .into()
}

fn color_field_row<'a>(app: &'a SettingsApp, p: Palette, field: ColorField) -> Element<'a, Message> {
    let color = field.get(&app.config.theme);
    let iced_col = to_iced_color(color);
    let hex_str = app
        .color_inputs
        .get(&field)
        .map(String::as_str)
        .unwrap_or("");
    let invalid = app.invalid_colors.contains(&field);
    let expanded = app.expanded_color == Some(field);

    let swatch = button(space().width(22).height(22))
        .padding(0)
        .on_press(Message::ToggleColorDrawer(field))
        .style(move |_theme, _status| button::Style {
            background: Some(Background::Color(iced_col)),
            border: Border {
                color: if expanded { p.primary } else { p.outline },
                width: if expanded { 2.0 } else { 1.0 },
                radius: Radius::from(7.0),
            },
            ..Default::default()
        });

    let hex_input = text_input("#RRGGBBAA", hex_str)
        .on_input(move |val| Message::ColorHexEdited(field, val))
        .padding(Padding::from([6, 10]))
        .size(12.5)
        .width(Length::Fixed(136.0))
        .style(move |t, s| text_input_style(p, invalid)(t, s));

    let header = row![
        column![
            text(field.label()).size(13.5).color(p.text),
            text(field.subtitle()).size(11.5).color(p.text_muted),
        ]
        .spacing(2)
        .width(Length::Fill),
        swatch,
        hex_input,
    ]
    .spacing(10)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    if !expanded {
        return header.into();
    }

    let drawer = container(
        column![
            channel_slider(p, "Red", color.r, field, ColorChannel::R),
            channel_slider(p, "Green", color.g, field, ColorChannel::G),
            channel_slider(p, "Blue", color.b, field, ColorChannel::B),
            channel_slider(p, "Alpha", color.a, field, ColorChannel::A),
        ]
        .spacing(6),
    )
    .padding(Padding::from([10, 12]))
    .width(Length::Fill)
    .style(move |_| inset_card(p));

    column![header, drawer].spacing(10).width(Length::Fill).into()
}

fn channel_slider<'a>(
    p: Palette,
    label: &'a str,
    value: u8,
    field: ColorField,
    channel: ColorChannel,
) -> Element<'a, Message> {
    row![
        text(label).size(11.5).color(p.text_secondary).width(Length::Fixed(48.0)),
        slider(0..=255, value, move |v| Message::ColorChannelChanged {
            field,
            channel,
            value: v,
        })
        .step(1)
        .width(Length::Fill)
        .style(move |t, s| slider_style(p, true)(t, s)),
        text(format!("{value:3}")).size(11.5).color(p.text_muted).width(Length::Fixed(32.0)),
    ]
    .spacing(10)
    .align_y(Alignment::Center)
    .width(Length::Fill)
    .into()
}
