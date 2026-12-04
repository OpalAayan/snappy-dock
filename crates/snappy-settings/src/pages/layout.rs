//! Page 1: Screen Placement, Auto-Hide, Exclusive Zone, and Edge Margins.

use iced::widget::{canvas, column, container};
use iced::{Element, Length};
use snappy_core::config::{Alignment, AutoHideMode, DockMode, ExclusiveZone, Layer, Position};

use crate::app::{Message, SettingsApp};
use crate::pages::ExclusiveZoneKind;
use crate::preview::PlacementCanvas;
use crate::theme::Palette;
use crate::widgets::{pref_group, segmented_row, slider_row_u32, toggle_row, warning_banner};

/// Renders the Layout & Visibility settings page.
pub fn view<'a>(app: &'a SettingsApp, p: Palette) -> Element<'a, Message> {
    let cfg = &app.config;

    let preview = container(
        canvas(PlacementCanvas {
            palette: p,
            position: cfg.position,
            alignment: cfg.alignment,
            full_width: cfg.full_width,
            on_select: Message::SetPosition,
        })
        .width(Length::Fill)
        .height(Length::Fixed(132.0)),
    )
    .width(Length::Fill);

    let placement_group = pref_group(
        p,
        "Screen Placement",
        "Anchor the dock to any screen edge and choose alignment along it.",
        vec![
            preview.into(),
            segmented_row(
                p,
                "Position",
                "Screen edge where the dock anchors",
                &[
                    ("Bottom", Position::Bottom),
                    ("Top", Position::Top),
                    ("Left", Position::Left),
                    ("Right", Position::Right),
                ],
                cfg.position,
                Message::SetPosition,
            ),
            segmented_row(
                p,
                "Alignment",
                "Position along the anchored edge",
                &[
                    ("Start", Alignment::Start),
                    ("Center", Alignment::Center),
                    ("End", Alignment::End),
                ],
                cfg.alignment,
                Message::SetAlignment,
            ),
            toggle_row(
                p,
                "Full-Width Bar",
                "Stretch the dock pill across the full monitor length",
                cfg.full_width,
                Message::SetFullWidth,
            ),
        ],
    );

    let ez_kind = match cfg.exclusive_zone {
        ExclusiveZone::Off => ExclusiveZoneKind::Off,
        ExclusiveZone::Auto => ExclusiveZoneKind::Auto,
        ExclusiveZone::Fixed(_) => ExclusiveZoneKind::Fixed,
    };
    let ez_px = match cfg.exclusive_zone {
        ExclusiveZone::Fixed(px) => px.clamp(16, 160),
        _ => 48,
    };

    let mut visibility_rows = vec![
        segmented_row(
            p,
            "Layer-Shell Layer",
            "Higher layers draw above normal and fullscreen windows",
            &[
                ("Overlay", Layer::Overlay),
                ("Top", Layer::Top),
                ("Bottom", Layer::Bottom),
                ("Bg", Layer::Background),
            ],
            cfg.layer,
            Message::SetLayer,
        ),
        segmented_row(
            p,
            "Auto-Hide Mode",
            "Always stays hidden until edge hover; Dodge hides when windows overlap",
            &[
                ("Never", AutoHideMode::Never),
                ("Always", AutoHideMode::Always),
                ("Dodge", AutoHideMode::Dodge),
            ],
            cfg.autohide_mode,
            Message::SetAutoHideMode,
        ),
        slider_row_u32(
            p,
            "Hotspot Delay",
            "Wait time before sliding away after the pointer leaves",
            0..=3000,
            50,
            cfg.hotspot_delay.min(3000),
            format!("{} ms", cfg.hotspot_delay),
            cfg.autohide_mode.is_enabled(),
            Message::SetHotspotDelay,
        ),
        segmented_row(
            p,
            "Exclusive Zone",
            "Reserve compositor margin so tiled windows do not cover the dock",
            &[
                ("Off", ExclusiveZoneKind::Off),
                ("Auto", ExclusiveZoneKind::Auto),
                ("Fixed", ExclusiveZoneKind::Fixed),
            ],
            ez_kind,
            Message::SetExclusiveZoneKind,
        ),
    ];

    if ez_kind == ExclusiveZoneKind::Fixed {
        visibility_rows.push(slider_row_u32(
            p,
            "Exclusive Zone Size",
            "Exact screen margin in logical pixels",
            16..=160,
            2,
            ez_px,
            format!("{ez_px} px"),
            true,
            Message::SetExclusiveZonePx,
        ));
    }

    if cfg.autohide_mode.is_enabled() && cfg.exclusive_zone != ExclusiveZone::Off {
        visibility_rows.push(warning_banner(
            p,
            "ExclusiveZone is ignored while Auto-Hide is active so hidden docks never leave a blank gap.",
        ));
    } else if cfg.mode == DockMode::Snappy && cfg.exclusive_zone != ExclusiveZone::Off {
        visibility_rows.push(warning_banner(
            p,
            "ExclusiveZone reserves only resting height; keep Off in Snappy mode for natural floating overlap.",
        ));
    }

    let visibility_group = pref_group(
        p,
        "Visibility & Layer",
        "Control compositor layering, Dodge Windows auto-hide, and tiling space reservation.",
        visibility_rows,
    );

    let margins_group = pref_group(
        p,
        "Edge Margins",
        "Extra offset in logical pixels between the dock and monitor edges.",
        vec![
            slider_row_u32(
                p,
                "Bottom Margin",
                "Gap from bottom screen edge",
                0..=100,
                1,
                cfg.margins.bottom.min(100),
                format!("{} px", cfg.margins.bottom),
                true,
                Message::SetMarginBottom,
            ),
            slider_row_u32(
                p,
                "Top Margin",
                "Gap from top screen edge",
                0..=100,
                1,
                cfg.margins.top.min(100),
                format!("{} px", cfg.margins.top),
                true,
                Message::SetMarginTop,
            ),
            slider_row_u32(
                p,
                "Left Margin",
                "Gap from left screen edge",
                0..=100,
                1,
                cfg.margins.left.min(100),
                format!("{} px", cfg.margins.left),
                true,
                Message::SetMarginLeft,
            ),
            slider_row_u32(
                p,
                "Right Margin",
                "Gap from right screen edge",
                0..=100,
                1,
                cfg.margins.right.min(100),
                format!("{} px", cfg.margins.right),
                true,
                Message::SetMarginRight,
            ),
        ],
    );

    column![placement_group, visibility_group, margins_group]
        .spacing(20)
        .width(Length::Fill)
        .into()
}
