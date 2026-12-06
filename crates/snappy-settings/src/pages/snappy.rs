//! Page 2: Dock Mode, Dual-Panel GPU Motion Lab Oscilloscope, Magnification Curve, and Spacing.

use gtk4::prelude::*;
use snappy_core::config::{DockMode, MagnificationCurve};

use crate::canvas::snappy_lab::SnappyLabWidget;
use crate::controller::{AppController, ChangeScope};
use crate::icons::UiIcon;
use crate::model::NumericField;
use crate::widgets::m3_segmented::SegmentedRow;
use crate::widgets::m3_slider::{SliderRowF64, SliderRowU32};
use crate::widgets::{info_banner, pref_group};

/// Builds Page 2 (`Snappy & Motion`) and subscribes to `CONFIG | PINNED | ICONS | THEME_MODE`.
pub fn build(ctrl: &AppController) -> gtk4::Box {
    let p = ctrl.palette();
    let cfg = ctrl.with_model(|m| m.config.clone());
    let snappy_enabled = cfg.mode == DockMode::Snappy;

    // 1. Motion Lab Group
    let mode_row = SegmentedRow::new(
        ctrl,
        "Dock Mode",
        "Static renders fixed icons; Snappy enables macOS-style VSync springs",
        &[("Static", DockMode::Static), ("Snappy", DockMode::Snappy)],
        cfg.mode,
        {
            let c = ctrl.clone();
            move |mode| c.mutate_config(|m| m.config.mode = mode)
        },
    );

    let lab = SnappyLabWidget::new(p, &cfg, ctrl.preview_icons(8));
    lab.set_margin_top(12);
    lab.set_margin_bottom(14);
    lab.set_margin_start(18);
    lab.set_margin_end(18);

    let (mode_group, _) = pref_group(
        "Motion Lab & Dock Mode",
        "Scrub across the wave oscilloscope or dock bar below to inspect spring physics and falloff.",
        &[mode_row.widget().upcast_ref(), lab.upcast_ref()],
    );

    // 2. Magnification & Spacing Group
    let (info_box, info_icon) = info_banner(
        "Switch Dock Mode to Snappy above to enable magnification curve controls.",
        p,
    );
    let info_rev = gtk4::Revealer::new();
    info_rev.set_transition_type(gtk4::RevealerTransitionType::SlideDown);
    info_rev.set_transition_duration(150);
    info_rev.set_reveal_child(!snappy_enabled);
    info_rev.set_child(Some(&info_box));

    let curve_row = SegmentedRow::new(
        ctrl,
        "Falloff Curve",
        "Shape of magnification wave across neighboring dock icons",
        &[
            ("Gaussian", MagnificationCurve::Gaussian),
            ("Cosine", MagnificationCurve::Cosine),
            ("Cubic", MagnificationCurve::Cubic),
            ("Linear", MagnificationCurve::Linear),
        ],
        cfg.curve,
        {
            let c = ctrl.clone();
            move |curve| c.mutate_config(|m| m.config.curve = curve)
        },
    );

    let peak_row = SliderRowF64::for_field(
        ctrl,
        NumericField::Magnification,
        "Peak Scale",
        "Maximum icon magnification under the cursor (1.00× resting up to 3.00×)",
        1.0..=3.0,
        0.05,
        1.0 + cfg.magnification.clamp(0.0, 2.0),
        2,
        snappy_enabled,
        |m, peak| m.config.magnification = ((peak - 1.0).clamp(0.0, 2.0) * 20.0).round() / 20.0,
    );

    let spread_row = SliderRowU32::for_field(
        ctrl,
        NumericField::Spread,
        "Neighbor Spread",
        "Number of adjacent icons affected on each side of the cursor",
        1..=6,
        1,
        None,
        snappy_enabled,
        cfg.spread.clamp(1, 6),
        |m, sp| m.config.spread = sp.clamp(1, 6),
    );

    let rise_row = SliderRowF64::for_field(
        ctrl,
        NumericField::RiseSpacing,
        "Rise Spacing",
        "How strongly magnified icons push neighboring icons apart",
        0.0..=2.0,
        0.05,
        cfg.rise_spacing.clamp(0.0, 2.0),
        2,
        snappy_enabled,
        |m, rs| m.config.rise_spacing = (rs.clamp(0.0, 2.0) * 20.0).round() / 20.0,
    );

    let spacing_row = SliderRowU32::for_field(
        ctrl,
        NumericField::IconSpacing,
        "Icon Spacing",
        "Base gap between resting icon cells",
        0..=24,
        1,
        None,
        true,
        cfg.icon_spacing.min(24),
        |m, sp| m.config.icon_spacing = sp.min(24),
    );

    let (tuning_group, _) = pref_group(
        "Magnification & Spacing",
        "Fine-tune falloff geometry, peak zoom scale, neighbor spread, and resting cell spacing.",
        &[
            info_rev.upcast_ref(),
            curve_row.widget().upcast_ref(),
            peak_row.widget().upcast_ref(),
            spread_row.widget().upcast_ref(),
            rise_row.widget().upcast_ref(),
            spacing_row.widget().upcast_ref(),
        ],
    );

    let root = gtk4::Box::new(gtk4::Orientation::Vertical, 20);
    root.set_hexpand(true);
    root.append(&mode_group);
    root.append(&tuning_group);

    let sync_scope = ChangeScope::CONFIG
        .union(ChangeScope::PINNED)
        .union(ChangeScope::ICONS)
        .union(ChangeScope::THEME_MODE);

    ctrl.connect_changed(move |c, scope| {
        if !scope.intersects(sync_scope) {
            return;
        }
        let pal = c.palette();
        let cfg = c.with_model(|m| m.config.clone());
        let snappy_on = cfg.mode == DockMode::Snappy;

        lab.sync(pal, &cfg, c.preview_icons(8));

        if !scope.intersects(ChangeScope::CONFIG.union(ChangeScope::THEME_MODE)) {
            return;
        }

        mode_row.set_selected(c, cfg.mode);
        curve_row.set_selected(c, cfg.curve);
        info_rev.set_reveal_child(!snappy_on);
        UiIcon::Info.apply_to(&info_icon, pal.info);

        peak_row.sync(
            c,
            1.0 + cfg.magnification.clamp(0.0, 2.0),
            &NumericField::Magnification.format_input(&cfg),
            snappy_on,
            pal,
        );
        spread_row.sync(
            c,
            cfg.spread.clamp(1, 6),
            &NumericField::Spread.format_input(&cfg),
            snappy_on,
            pal,
        );
        rise_row.sync(
            c,
            cfg.rise_spacing.clamp(0.0, 2.0),
            &NumericField::RiseSpacing.format_input(&cfg),
            snappy_on,
            pal,
        );
        spacing_row.sync(
            c,
            cfg.icon_spacing.min(24),
            &NumericField::IconSpacing.format_input(&cfg),
            true,
            pal,
        );
    });

    root
}
