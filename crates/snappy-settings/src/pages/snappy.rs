//! Page 2: Dock Mode, Interactive Magnification Curve Simulator, Spacing, and Timing.

use iced::widget::{canvas, column, container};
use iced::{Element, Length};
use snappy_core::config::{DockMode, MagnificationCurve};

use crate::app::{Message, SettingsApp};
use crate::preview::SnappyPreviewCanvas;
use crate::theme::Palette;
use crate::widgets::{
    info_banner, pref_group, segmented_row, slider_row_f64, slider_row_u32, warning_banner,
};

/// Renders the Snappy & Motion settings page.
pub fn view<'a>(app: &'a SettingsApp, p: Palette) -> Element<'a, Message> {
    let cfg = &app.config;
    let snappy_enabled = cfg.mode == DockMode::Snappy;

    let preview = container(
        canvas(SnappyPreviewCanvas { palette: p, cfg })
            .width(Length::Fill)
            .height(Length::Fixed(140.0)),
    )
    .width(Length::Fill);

    let mode_group = pref_group(
        p,
        "Animation Mode & Live Curve Simulator",
        "Hover the preview dock below to feel curve falloff and neighbor separation live.",
        vec![
            segmented_row(
                p,
                "Dock Mode",
                "Static renders fixed icons; Snappy enables macOS-style VSync springs",
                &[("Static", DockMode::Static), ("Snappy", DockMode::Snappy)],
                cfg.mode,
                Message::SetMode,
            ),
            preview.into(),
        ],
    );

    let mut tuning_rows: Vec<Element<'a, Message>> = Vec::new();
    if !snappy_enabled {
        tuning_rows.push(info_banner(
            p,
            "Switch Dock Mode to Snappy above to enable magnification curve controls.",
        ));
    }

    tuning_rows.push(segmented_row(
        p,
        "Falloff Curve",
        "Shape of magnification across neighboring dock icons",
        &[
            ("Gaussian", MagnificationCurve::Gaussian),
            ("Cosine", MagnificationCurve::Cosine),
            ("Cubic", MagnificationCurve::Cubic),
            ("Linear", MagnificationCurve::Linear),
        ],
        cfg.curve,
        Message::SetCurve,
    ));

    tuning_rows.push(slider_row_f64(
        p,
        "Magnification Boost",
        "Extra peak scale factor under cursor (0.78 = 1.78x, 1.00 = 2.00x)",
        0.0..=2.0,
        0.05,
        cfg.magnification.clamp(0.0, 2.0),
        format!("{:.2}x", 1.0 + cfg.magnification.clamp(0.0, 2.0)),
        snappy_enabled,
        Message::SetMagnification,
    ));

    tuning_rows.push(slider_row_u32(
        p,
        "Neighbor Spread",
        "Number of adjacent icons affected on each side of the cursor",
        1..=6,
        1,
        cfg.spread.clamp(1, 6),
        format!("{} icons", cfg.spread.clamp(1, 6)),
        snappy_enabled,
        Message::SetSpread,
    ));

    tuning_rows.push(slider_row_f64(
        p,
        "Rise Spacing",
        "How strongly magnified icons push neighboring icons apart",
        0.0..=2.0,
        0.05,
        cfg.rise_spacing.clamp(0.0, 2.0),
        format!("{:.2}", cfg.rise_spacing.clamp(0.0, 2.0)),
        snappy_enabled,
        Message::SetRiseSpacing,
    ));

    tuning_rows.push(slider_row_u32(
        p,
        "Icon Spacing",
        "Base gap between resting icon cells",
        0..=24,
        1,
        cfg.icon_spacing.min(24),
        format!("{} px", cfg.icon_spacing),
        true,
        Message::SetIconSpacing,
    ));

    tuning_rows.push(slider_row_u32(
        p,
        "Contract Delay",
        "Grace period before icons shrink back after the pointer leaves",
        0..=2000,
        50,
        cfg.contract_delay.min(2000),
        format!("{} ms", cfg.contract_delay),
        snappy_enabled,
        Message::SetContractDelay,
    ));

    if snappy_enabled
        && cfg.autohide_mode.is_enabled()
        && cfg.contract_delay > 0
        && cfg.contract_delay >= cfg.hotspot_delay
    {
        tuning_rows.push(warning_banner(
            p,
            "ContractDelay should stay smaller than HotspotDelay so icons settle before auto-hide slides.",
        ));
    }

    let tuning_group = pref_group(
        p,
        "Magnification & Spacing",
        "Fine-tune physics, neighbor spread, and timing.",
        tuning_rows,
    );

    column![mode_group, tuning_group]
        .spacing(20)
        .width(Length::Fill)
        .into()
}
