//! Page 1: Screen Placement, Auto-Hide, Exclusive Zone, and Edge Margins.

use gtk4::prelude::*;
use snappy_core::config::{Alignment, AutoHideMode, DockMode, ExclusiveZone, Layer, Position};

use crate::canvas::placement::PlacementWidget;
use crate::controller::{AppController, ChangeScope};
use crate::model::{ExclusiveZoneKind, NumericField};
use crate::widgets::m3_segmented::SegmentedRow;
use crate::widgets::m3_slider::SliderRowU32;
use crate::widgets::{pref_group, toggle_row, warning_banner};

/// Builds Page 1 (`Layout & Visibility`) and subscribes to `CONFIG | THEME_MODE`.
pub fn build(ctrl: &AppController) -> gtk4::Box {
    let p = ctrl.palette();
    let cfg = ctrl.with_model(|m| m.config.clone());

    // 1. Placement Group
    let placement = PlacementWidget::new(p, cfg.position, cfg.alignment, cfg.full_width);
    placement.set_margin_top(12);
    placement.set_margin_bottom(12);
    placement.set_margin_start(18);
    placement.set_margin_end(18);
    {
        let c = ctrl.clone();
        placement.connect_selected(move |pos| c.mutate_config(|m| m.config.position = pos));
    }

    let pos_row = SegmentedRow::new(
        ctrl,
        "Position",
        "Screen edge where the dock anchors",
        &[
            ("Bottom", Position::Bottom),
            ("Top", Position::Top),
            ("Left", Position::Left),
            ("Right", Position::Right),
        ],
        cfg.position,
        {
            let c = ctrl.clone();
            move |pos| c.mutate_config(|m| m.config.position = pos)
        },
    );

    let align_row = SegmentedRow::new(
        ctrl,
        "Alignment",
        "Position along the anchored edge",
        &[
            ("Start", Alignment::Start),
            ("Center", Alignment::Center),
            ("End", Alignment::End),
        ],
        cfg.alignment,
        {
            let c = ctrl.clone();
            move |align| c.mutate_config(|m| m.config.alignment = align)
        },
    );

    let (fw_row, fw_switch) = toggle_row(
        ctrl,
        "Full-Width Bar",
        "Stretch the dock pill across the full monitor length",
        cfg.full_width,
        {
            let c = ctrl.clone();
            move |fw| c.mutate_config(|m| m.config.full_width = fw)
        },
    );

    let (placement_group, _) = pref_group(
        "Screen Placement",
        "Anchor the dock to any screen edge and choose alignment along it.",
        &[
            placement.upcast_ref(),
            pos_row.widget().upcast_ref(),
            align_row.widget().upcast_ref(),
            fw_row.upcast_ref(),
        ],
    );

    // 2. Visibility & Layer Group
    let ez_kind = match cfg.exclusive_zone {
        ExclusiveZone::Off => ExclusiveZoneKind::Off,
        ExclusiveZone::Auto => ExclusiveZoneKind::Auto,
        ExclusiveZone::Fixed(_) => ExclusiveZoneKind::Fixed,
    };
    let ez_px = match cfg.exclusive_zone {
        ExclusiveZone::Fixed(px) => px.clamp(16, 160),
        _ => 48,
    };

    let layer_row = SegmentedRow::new(
        ctrl,
        "Layer-Shell Layer",
        "Higher layers draw above normal and fullscreen windows",
        &[
            ("Overlay", Layer::Overlay),
            ("Top", Layer::Top),
            ("Bottom", Layer::Bottom),
            ("Bg", Layer::Background),
        ],
        cfg.layer,
        {
            let c = ctrl.clone();
            move |layer| c.mutate_config(|m| m.config.layer = layer)
        },
    );

    let autohide_row = SegmentedRow::new(
        ctrl,
        "Auto-Hide Mode",
        "Always stays hidden until edge hover; Dodge hides when windows overlap",
        &[
            ("Never", AutoHideMode::Never),
            ("Always", AutoHideMode::Always),
            ("Dodge", AutoHideMode::Dodge),
        ],
        cfg.autohide_mode,
        {
            let c = ctrl.clone();
            move |mode| c.mutate_config(|m| m.config.autohide_mode = mode)
        },
    );

    let hotspot_row = SliderRowU32::for_field(
        ctrl,
        NumericField::HotspotDelay,
        "Hotspot Delay",
        "Wait time before sliding away after the pointer leaves",
        0..=3000,
        50,
        None,
        cfg.autohide_mode.is_enabled(),
        cfg.hotspot_delay.min(3000),
        |m, ms| m.config.hotspot_delay = ms.min(3000),
    );

    let ez_row = SegmentedRow::new(
        ctrl,
        "Exclusive Zone",
        "Reserve compositor margin so tiled windows do not cover the dock",
        &[
            ("Off", ExclusiveZoneKind::Off),
            ("Auto", ExclusiveZoneKind::Auto),
            ("Fixed", ExclusiveZoneKind::Fixed),
        ],
        ez_kind,
        {
            let c = ctrl.clone();
            move |kind| {
                c.mutate_config(|m| {
                    m.config.exclusive_zone = match kind {
                        ExclusiveZoneKind::Off => ExclusiveZone::Off,
                        ExclusiveZoneKind::Auto => ExclusiveZone::Auto,
                        ExclusiveZoneKind::Fixed => {
                            let existing = match m.config.exclusive_zone {
                                ExclusiveZone::Fixed(px) if px > 0 => px,
                                _ => 48,
                            };
                            ExclusiveZone::Fixed(existing)
                        }
                    };
                });
            }
        },
    );

    let ez_px_row = SliderRowU32::for_field(
        ctrl,
        NumericField::ExclusiveZonePx,
        "Exclusive Zone Size",
        "Exact screen margin in logical pixels",
        16..=160,
        2,
        None,
        true,
        ez_px,
        |m, px| m.config.exclusive_zone = ExclusiveZone::Fixed(px.clamp(16, 160)),
    );
    let ez_px_revealer = gtk4::Revealer::new();
    ez_px_revealer.set_transition_type(gtk4::RevealerTransitionType::SlideDown);
    ez_px_revealer.set_transition_duration(150);
    ez_px_revealer.set_reveal_child(ez_kind == ExclusiveZoneKind::Fixed);
    ez_px_revealer.set_child(Some(ez_px_row.widget()));

    let (warn_autohide_box, warn_autohide_icon) = warning_banner(
        "ExclusiveZone is ignored while Auto-Hide is active so hidden docks never leave a blank gap.",
        p,
    );
    let warn_autohide_rev = gtk4::Revealer::new();
    warn_autohide_rev.set_transition_type(gtk4::RevealerTransitionType::SlideDown);
    warn_autohide_rev.set_transition_duration(150);
    warn_autohide_rev.set_reveal_child(
        cfg.autohide_mode.is_enabled() && cfg.exclusive_zone != ExclusiveZone::Off,
    );
    warn_autohide_rev.set_child(Some(&warn_autohide_box));

    let (warn_snappy_box, warn_snappy_icon) = warning_banner(
        "ExclusiveZone reserves only resting height; keep Off in Snappy mode for natural floating overlap.",
        p,
    );
    let warn_snappy_rev = gtk4::Revealer::new();
    warn_snappy_rev.set_transition_type(gtk4::RevealerTransitionType::SlideDown);
    warn_snappy_rev.set_transition_duration(150);
    warn_snappy_rev.set_reveal_child(
        !cfg.autohide_mode.is_enabled()
            && cfg.mode == DockMode::Snappy
            && cfg.exclusive_zone != ExclusiveZone::Off,
    );
    warn_snappy_rev.set_child(Some(&warn_snappy_box));

    let (visibility_group, _) = pref_group(
        "Visibility & Layer",
        "Control compositor layering, Dodge Windows auto-hide, and tiling space reservation.",
        &[
            layer_row.widget().upcast_ref(),
            autohide_row.widget().upcast_ref(),
            hotspot_row.widget().upcast_ref(),
            ez_row.widget().upcast_ref(),
            ez_px_revealer.upcast_ref(),
            warn_autohide_rev.upcast_ref(),
            warn_snappy_rev.upcast_ref(),
        ],
    );

    // 3. Edge Margins Group
    let margin_bottom_row = SliderRowU32::for_field(
        ctrl,
        NumericField::MarginBottom,
        "Bottom Margin",
        "Gap from bottom screen edge",
        0..=100,
        1,
        None,
        true,
        cfg.margins.bottom.min(100),
        |m, v| m.config.margins.bottom = v.min(100),
    );
    let margin_top_row = SliderRowU32::for_field(
        ctrl,
        NumericField::MarginTop,
        "Top Margin",
        "Gap from top screen edge",
        0..=100,
        1,
        None,
        true,
        cfg.margins.top.min(100),
        |m, v| m.config.margins.top = v.min(100),
    );
    let margin_left_row = SliderRowU32::for_field(
        ctrl,
        NumericField::MarginLeft,
        "Left Margin",
        "Gap from left screen edge",
        0..=100,
        1,
        None,
        true,
        cfg.margins.left.min(100),
        |m, v| m.config.margins.left = v.min(100),
    );
    let margin_right_row = SliderRowU32::for_field(
        ctrl,
        NumericField::MarginRight,
        "Right Margin",
        "Gap from right screen edge",
        0..=100,
        1,
        None,
        true,
        cfg.margins.right.min(100),
        |m, v| m.config.margins.right = v.min(100),
    );

    let (margins_group, _) = pref_group(
        "Edge Margins",
        "Extra offset in logical pixels between the dock and monitor edges.",
        &[
            margin_bottom_row.widget().upcast_ref(),
            margin_top_row.widget().upcast_ref(),
            margin_left_row.widget().upcast_ref(),
            margin_right_row.widget().upcast_ref(),
        ],
    );

    let root = gtk4::Box::new(gtk4::Orientation::Vertical, 20);
    root.set_hexpand(true);
    root.append(&placement_group);
    root.append(&visibility_group);
    root.append(&margins_group);

    // Sync listener
    ctrl.connect_changed(move |c, scope| {
        if !scope.intersects(ChangeScope::CONFIG.union(ChangeScope::THEME_MODE)) {
            return;
        }
        let pal = c.palette();
        let cfg = c.with_model(|m| m.config.clone());

        placement.sync(pal, cfg.position, cfg.alignment, cfg.full_width);
        pos_row.set_selected(c, cfg.position);
        align_row.set_selected(c, cfg.alignment);
        fw_switch.set_palette(pal);
        if fw_switch.is_active() != cfg.full_width {
            fw_switch.set_active(cfg.full_width);
        }

        layer_row.set_selected(c, cfg.layer);
        autohide_row.set_selected(c, cfg.autohide_mode);
        hotspot_row.sync(
            c,
            cfg.hotspot_delay.min(3000),
            &NumericField::HotspotDelay.format_input(&cfg),
            cfg.autohide_mode.is_enabled(),
            pal,
        );

        let ez_k = match cfg.exclusive_zone {
            ExclusiveZone::Off => ExclusiveZoneKind::Off,
            ExclusiveZone::Auto => ExclusiveZoneKind::Auto,
            ExclusiveZone::Fixed(_) => ExclusiveZoneKind::Fixed,
        };
        let ez_p = match cfg.exclusive_zone {
            ExclusiveZone::Fixed(px) => px.clamp(16, 160),
            _ => 48,
        };
        ez_row.set_selected(c, ez_k);
        ez_px_revealer.set_reveal_child(ez_k == ExclusiveZoneKind::Fixed);
        ez_px_row.sync(
            c,
            ez_p,
            &NumericField::ExclusiveZonePx.format_input(&cfg),
            true,
            pal,
        );

        let auto_warn = cfg.autohide_mode.is_enabled() && cfg.exclusive_zone != ExclusiveZone::Off;
        warn_autohide_rev.set_reveal_child(auto_warn);
        warn_snappy_rev.set_reveal_child(
            !auto_warn && cfg.mode == DockMode::Snappy && cfg.exclusive_zone != ExclusiveZone::Off,
        );
        crate::icons::UiIcon::Warning.apply_to(&warn_autohide_icon, pal.warning);
        crate::icons::UiIcon::Warning.apply_to(&warn_snappy_icon, pal.warning);

        margin_bottom_row.sync(
            c,
            cfg.margins.bottom.min(100),
            &NumericField::MarginBottom.format_input(&cfg),
            true,
            pal,
        );
        margin_top_row.sync(
            c,
            cfg.margins.top.min(100),
            &NumericField::MarginTop.format_input(&cfg),
            true,
            pal,
        );
        margin_left_row.sync(
            c,
            cfg.margins.left.min(100),
            &NumericField::MarginLeft.format_input(&cfg),
            true,
            pal,
        );
        margin_right_row.sync(
            c,
            cfg.margins.right.min(100),
            &NumericField::MarginRight.format_input(&cfg),
            true,
            pal,
        );
    });

    root
}
