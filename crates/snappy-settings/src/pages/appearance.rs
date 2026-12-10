//! Page 3: Live Theme Preview, 10 Presets, Inline XDG Icon Picker, Typography, and Custom RGBA Colors.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gtk4::gdk;
use gtk4::prelude::*;
use snappy_core::color::Color;
use snappy_core::config::FontWeight;

use crate::canvas::theme_preview::ThemePreviewWidget;
use crate::controller::{AppController, ChangeScope};
use crate::model::{ColorChannel, ColorField, NumericField};
use crate::presets::PRESETS;
use crate::theme::{Palette, to_gdk_rgba};
use crate::widgets::inline_picker::InlineThemePicker;
use crate::widgets::m3_segmented::SegmentedRow;
use crate::widgets::m3_slider::{ColorChannelSlider, SliderRowU32};
use crate::widgets::{action_row, pref_group, sync_entry_if_unfocused, text_row};

struct ColorRowWidgets {
    field: ColorField,
    swatch_btn: gtk4::Button,
    swatch_area: gtk4::DrawingArea,
    swatch_col: Rc<RefCell<(gdk::RGBA, Palette, bool)>>,
    hex_entry: gtk4::Entry,
    r_slider: ColorChannelSlider,
    g_slider: ColorChannelSlider,
    b_slider: ColorChannelSlider,
    a_slider: ColorChannelSlider,
}

/// Builds Page 3 (`Appearance & Theme`) and returns `(root, close_drawers)` for `Escape` handling.
pub fn build(ctrl: &AppController) -> (gtk4::Box, Box<dyn Fn() -> bool>) {
    let p = ctrl.palette();
    let (cfg, icon_themes) = ctrl.with_model(|m| (m.config.clone(), m.icon_themes.clone()));

    // 1. Live Preview
    let preview = ThemePreviewWidget::new(p, &cfg, ctrl.preview_icons(5));
    preview.set_margin_top(12);
    preview.set_margin_bottom(14);
    preview.set_margin_start(18);
    preview.set_margin_end(18);
    let (preview_group, _) = pref_group(
        "Live Dock & Menu Preview",
        "Updates immediately as you switch presets, radii, borders, or custom RGBA colors.",
        &[preview.upcast_ref()],
    );

    // 2. 10 Presets Grid (2 rows × 5 cols)
    let presets_grid = gtk4::Grid::new();
    presets_grid.set_row_spacing(8);
    presets_grid.set_column_spacing(8);
    presets_grid.set_column_homogeneous(true);
    presets_grid.set_hexpand(true);
    presets_grid.set_margin_top(12);
    presets_grid.set_margin_bottom(14);
    presets_grid.set_margin_start(18);
    presets_grid.set_margin_end(18);

    let mut preset_buttons: Vec<(usize, gtk4::Button)> = Vec::with_capacity(PRESETS.len());
    for (idx, preset) in PRESETS.iter().enumerate() {
        let swatch_bg = Color::parse(preset.swatch_bg)
            .map(to_gdk_rgba)
            .unwrap_or(p.surface_high);
        let swatch_accent = Color::parse(preset.swatch_accent)
            .map(to_gdk_rgba)
            .unwrap_or(p.primary);

        let swatch_area = gtk4::DrawingArea::new();
        swatch_area.set_content_width(26);
        swatch_area.set_content_height(26);
        swatch_area.set_halign(gtk4::Align::Center);
        swatch_area.set_draw_func(move |_, cr, w, h| {
            let wf = w as f64;
            let hf = h as f64;
            let r = 10.0;
            // Background rounded square
            cr.new_sub_path();
            cr.arc(wf - r, r, r, -std::f64::consts::FRAC_PI_2, 0.0);
            cr.arc(wf - r, hf - r, r, 0.0, std::f64::consts::FRAC_PI_2);
            cr.arc(
                r,
                hf - r,
                r,
                std::f64::consts::FRAC_PI_2,
                std::f64::consts::PI,
            );
            cr.arc(
                r,
                r,
                r,
                std::f64::consts::PI,
                3.0 * std::f64::consts::FRAC_PI_2,
            );
            cr.close_path();
            cr.set_source_rgba(
                f64::from(swatch_bg.red()),
                f64::from(swatch_bg.green()),
                f64::from(swatch_bg.blue()),
                1.0,
            );
            let _ = cr.fill_preserve();
            cr.set_line_width(1.0);
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.16);
            let _ = cr.stroke();

            // Center accent dot
            cr.arc(wf * 0.5, hf * 0.5, 5.2, 0.0, std::f64::consts::TAU);
            cr.set_source_rgba(
                f64::from(swatch_accent.red()),
                f64::from(swatch_accent.green()),
                f64::from(swatch_accent.blue()),
                1.0,
            );
            let _ = cr.fill();
        });

        let lbl = gtk4::Label::new(Some(preset.name));
        lbl.set_halign(gtk4::Align::Center);
        lbl.add_css_class("dim-label");

        let card_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        card_box.set_halign(gtk4::Align::Center);
        card_box.append(&swatch_area);
        card_box.append(&lbl);

        let btn = gtk4::Button::new();
        btn.set_child(Some(&card_box));
        btn.add_css_class("preset-card");
        if preset.matches(&cfg.theme) {
            btn.add_css_class("selected");
        }
        let c = ctrl.clone();
        btn.connect_clicked(move |_| {
            c.mutate_config(|m| preset.apply_to(&mut m.config.theme));
        });

        presets_grid.attach(&btn, (idx % 5) as i32, (idx / 5) as i32, 1, 1);
        preset_buttons.push((idx, btn));
    }

    let (presets_group, _) = pref_group(
        "Theme Presets",
        "One-click color schemes covering both the dock bar and context menus.",
        &[presets_grid.upcast_ref()],
    );

    // 3. Icons & Typography
    let icon_size_row = SliderRowU32::for_field(
        ctrl,
        NumericField::IconSize,
        "Icon Size",
        "Resting app icon size in logical pixels",
        16..=128,
        2,
        None,
        true,
        cfg.icon_size.clamp(16, 128),
        |m, sz| m.config.icon_size = sz.clamp(16, 128),
    );

    let theme_picker = InlineThemePicker::new(
        "Icon Theme",
        "Search installed XDG themes or enter a custom theme name",
        &cfg.icon_theme,
        icon_themes,
        p,
        {
            let c = ctrl.clone();
            move |selected| {
                let trimmed = selected.trim().to_string();
                c.mutate_config_reload_icons(|m| {
                    m.config.icon_theme = if trimmed.eq_ignore_ascii_case("default") {
                        String::new()
                    } else {
                        trimmed
                    };
                    m.refresh_theme_picker_list();
                });
            }
        },
    );

    let (fallback_row, fallback_entry) = text_row(
        ctrl,
        "Fallback Icon",
        "Icon name when no app icon matches",
        "application-x-executable",
        &cfg.icon_fallback,
        220,
        {
            let c = ctrl.clone();
            move |val| c.mutate_config_reload_icons(|m| m.config.icon_fallback = val)
        },
    );

    let (font_family_row, font_family_entry) = text_row(
        ctrl,
        "Font Family",
        "Font used for tooltips, menus, and Nerd Font glyphs",
        "Sans",
        &cfg.font_family,
        220,
        {
            let c = ctrl.clone();
            move |val| c.mutate_config(|m| m.config.font_family = val)
        },
    );

    let font_weight_row = SegmentedRow::new(
        ctrl,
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
        {
            let c = ctrl.clone();
            move |w| c.mutate_config(|m| m.config.font_weight = w)
        },
    );

    let (icons_font_group, _) = pref_group(
        "Icons & Typography",
        "Configure icon rasterization size, XDG icon theme, and text rendering font.",
        &[
            icon_size_row.widget().upcast_ref(),
            theme_picker.widget().upcast_ref(),
            fallback_row.upcast_ref(),
            font_family_row.upcast_ref(),
            font_weight_row.widget().upcast_ref(),
        ],
    );

    // 4. Shape & Custom Palette (with smooth gtk4::Revealer for 14 RGBA fields)
    let border_row = SliderRowU32::for_field(
        ctrl,
        NumericField::BorderWidth,
        "Border Width",
        "Dock outline stroke width",
        0..=6,
        1,
        None,
        true,
        cfg.theme.border_width.min(6),
        |m, bw| m.config.theme.border_width = bw.min(6),
    );

    let radius_row = SliderRowU32::for_field(
        ctrl,
        NumericField::Radius,
        "Corner Radius",
        "Rounded corner radius of the dock pill",
        0..=32,
        1,
        None,
        true,
        cfg.theme.radius.min(32),
        |m, r| m.config.theme.radius = r.min(32),
    );

    let expanded_field: Rc<RefCell<Option<ColorField>>> = Rc::new(RefCell::new(None));
    let show_colors = Rc::new(RefCell::new(false));
    let color_toggle_btn = gtk4::Button::with_label("Edit 14 Custom Colors");
    color_toggle_btn.add_css_class("tonal-pill");
    color_toggle_btn.set_valign(gtk4::Align::Center);
    let (custom_toggle_row, _) = action_row(
        "Custom RGBA Colors",
        "Click any color swatch to adjust R, G, B, Alpha sliders or paste #RRGGBBAA / rgba()",
        &color_toggle_btn,
    );

    let colors_drawer_box = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    let dock_sec_lbl = gtk4::Label::new(Some("Dock Bar Colors"));
    dock_sec_lbl.set_xalign(0.0);
    dock_sec_lbl.add_css_class("accent-label");
    dock_sec_lbl.set_margin_top(10);
    dock_sec_lbl.set_margin_bottom(4);
    dock_sec_lbl.set_margin_start(18);
    colors_drawer_box.append(&dock_sec_lbl);

    let mut color_rows: Vec<ColorRowWidgets> = Vec::with_capacity(ColorField::ALL.len());
    let row_map: Rc<RefCell<HashMap<ColorField, gtk4::Revealer>>> =
        Rc::new(RefCell::new(HashMap::new()));
    let swatch_btn_map: Rc<RefCell<HashMap<ColorField, gtk4::Button>>> =
        Rc::new(RefCell::new(HashMap::new()));

    let build_color_field = |field: ColorField| {
        let color = field.get(&cfg.theme);
        let swatch_col = Rc::new(RefCell::new((to_gdk_rgba(color), p, false)));

        let swatch_area = gtk4::DrawingArea::new();
        swatch_area.set_content_width(24);
        swatch_area.set_content_height(24);
        {
            let sc = Rc::clone(&swatch_col);
            swatch_area.set_draw_func(move |_, cr, w, h| {
                let (rgba, _, _) = *sc.borrow();
                // Checkerboard subtle backdrop for alpha visibility
                cr.set_source_rgba(0.25, 0.25, 0.30, 1.0);
                cr.rectangle(0.0, 0.0, w as f64, h as f64);
                let _ = cr.fill();
                cr.set_source_rgba(
                    f64::from(rgba.red()),
                    f64::from(rgba.green()),
                    f64::from(rgba.blue()),
                    f64::from(rgba.alpha()),
                );
                cr.rectangle(0.0, 0.0, w as f64, h as f64);
                let _ = cr.fill();
            });
        }

        let swatch_btn = gtk4::Button::new();
        swatch_btn.set_child(Some(&swatch_area));
        swatch_btn.add_css_class("color-swatch-btn");
        swatch_btn.set_valign(gtk4::Align::Center);
        swatch_btn.set_overflow(gtk4::Overflow::Hidden);

        let hex_entry = gtk4::Entry::new();
        hex_entry.set_placeholder_text(Some("#RRGGBBAA"));
        hex_entry.set_text(&color.to_hex_string());
        hex_entry.set_width_request(136);
        hex_entry.set_valign(gtk4::Align::Center);
        hex_entry.add_css_class("text-entry");

        let labels = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        labels.set_hexpand(true);
        labels.set_valign(gtk4::Align::Center);
        let t_lbl = gtk4::Label::new(Some(field.label()));
        t_lbl.set_xalign(0.0);
        t_lbl.add_css_class("row-title");
        let s_lbl = gtk4::Label::new(Some(field.subtitle()));
        s_lbl.set_xalign(0.0);
        s_lbl.add_css_class("row-subtitle");
        labels.append(&t_lbl);
        labels.append(&s_lbl);

        let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        header.append(&labels);
        header.append(&swatch_btn);
        header.append(&hex_entry);

        let make_channel_cb = |channel: ColorChannel| {
            let c = ctrl.clone();
            move |v: u8| {
                c.mutate_config(|m| {
                    let mut col = field.get(&m.config.theme);
                    match channel {
                        ColorChannel::R => col.r = v,
                        ColorChannel::G => col.g = v,
                        ColorChannel::B => col.b = v,
                        ColorChannel::A => col.a = v,
                    }
                    field.set(&mut m.config.theme, col);
                });
            }
        };

        let r_slider = ColorChannelSlider::new(
            ctrl,
            "Red",
            gdk::RGBA::new(0.95, 0.38, 0.42, 1.0),
            color.r,
            make_channel_cb(ColorChannel::R),
        );
        let g_slider = ColorChannelSlider::new(
            ctrl,
            "Green",
            gdk::RGBA::new(0.42, 0.85, 0.56, 1.0),
            color.g,
            make_channel_cb(ColorChannel::G),
        );
        let b_slider = ColorChannelSlider::new(
            ctrl,
            "Blue",
            gdk::RGBA::new(0.42, 0.70, 0.98, 1.0),
            color.b,
            make_channel_cb(ColorChannel::B),
        );
        let a_slider = ColorChannelSlider::new(
            ctrl,
            "Alpha",
            p.primary,
            color.a,
            make_channel_cb(ColorChannel::A),
        );

        let drawer_card = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        drawer_card.add_css_class("inset-card");
        drawer_card.set_margin_top(10);
        drawer_card.append(r_slider.widget());
        drawer_card.append(g_slider.widget());
        drawer_card.append(b_slider.widget());
        drawer_card.append(a_slider.widget());

        let drawer_rev = gtk4::Revealer::new();
        drawer_rev.set_transition_type(gtk4::RevealerTransitionType::SlideDown);
        drawer_rev.set_transition_duration(150);
        drawer_rev.set_reveal_child(false);
        drawer_rev.set_child(Some(&drawer_card));

        // Swatch toggles drawer
        {
            let exp_ref = Rc::clone(&expanded_field);
            let rmap = Rc::clone(&row_map);
            let bmap = Rc::clone(&swatch_btn_map);
            swatch_btn.connect_clicked(move |_| {
                let mut cur = exp_ref.borrow_mut();
                let next = if *cur == Some(field) {
                    None
                } else {
                    Some(field)
                };
                *cur = next;
                for (&f, rev) in rmap.borrow().iter() {
                    rev.set_reveal_child(next == Some(f));
                }
                for (&f, btn) in bmap.borrow().iter() {
                    if next == Some(f) {
                        btn.add_css_class("expanded");
                    } else {
                        btn.remove_css_class("expanded");
                    }
                }
            });
        }

        // Hex input live parser
        {
            let c = ctrl.clone();
            hex_entry.connect_changed(move |e| {
                if c.is_syncing() {
                    return;
                }
                let raw = e.text().to_string();
                match Color::parse(&raw) {
                    Ok(parsed) => {
                        e.remove_css_class("invalid");
                        c.mutate_config(|m| field.set(&mut m.config.theme, parsed));
                    }
                    Err(_) => {
                        e.add_css_class("invalid");
                    }
                }
            });
        }

        row_map.borrow_mut().insert(field, drawer_rev.clone());
        swatch_btn_map
            .borrow_mut()
            .insert(field, swatch_btn.clone());

        let outer = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        outer.set_margin_top(9);
        outer.set_margin_bottom(9);
        outer.set_margin_start(18);
        outer.set_margin_end(18);
        outer.append(&header);
        outer.append(&drawer_rev);
        colors_drawer_box.append(&outer);

        ColorRowWidgets {
            field,
            swatch_btn,
            swatch_area,
            swatch_col,
            hex_entry,
            r_slider,
            g_slider,
            b_slider,
            a_slider,
        }
    };

    for &f in ColorField::DOCK_FIELDS {
        color_rows.push(build_color_field(f));
    }

    let menu_sec_lbl = gtk4::Label::new(Some("Context Menu & Tooltip Colors"));
    menu_sec_lbl.set_xalign(0.0);
    menu_sec_lbl.add_css_class("accent-label");
    menu_sec_lbl.set_margin_top(12);
    menu_sec_lbl.set_margin_bottom(4);
    menu_sec_lbl.set_margin_start(18);
    colors_drawer_box.append(&menu_sec_lbl);

    for &f in ColorField::MENU_FIELDS {
        color_rows.push(build_color_field(f));
    }

    let custom_colors_revealer = gtk4::Revealer::new();
    custom_colors_revealer.set_transition_type(gtk4::RevealerTransitionType::SlideDown);
    custom_colors_revealer.set_transition_duration(180);
    custom_colors_revealer.set_reveal_child(false);
    custom_colors_revealer.set_child(Some(&colors_drawer_box));

    {
        let sc = Rc::clone(&show_colors);
        let rev = custom_colors_revealer.clone();
        let btn = color_toggle_btn.clone();
        color_toggle_btn.connect_clicked(move |_| {
            let now_open = {
                let mut st = sc.borrow_mut();
                *st = !*st;
                *st
            };
            rev.set_reveal_child(now_open);
            btn.set_label(if now_open {
                "Hide Color Table"
            } else {
                "Edit 14 Custom Colors"
            });
        });
    }

    let (colors_group, _) = pref_group(
        "Shape & Custom Palette",
        "Fine-tune pill geometry or override individual dock and menu RGBA values.",
        &[
            border_row.widget().upcast_ref(),
            radius_row.widget().upcast_ref(),
            custom_toggle_row.upcast_ref(),
            custom_colors_revealer.upcast_ref(),
        ],
    );

    let root = gtk4::Box::new(gtk4::Orientation::Vertical, 20);
    root.set_hexpand(true);
    root.append(&preview_group);
    root.append(&presets_group);
    root.append(&icons_font_group);
    root.append(&colors_group);

    // Sync listener
    let tp_sync = theme_picker.clone();
    let sync_scope = ChangeScope::CONFIG
        .union(ChangeScope::PINNED)
        .union(ChangeScope::ICONS)
        .union(ChangeScope::THEME_MODE);

    let expanded_sync = Rc::clone(&expanded_field);
    ctrl.connect_changed(move |c, scope| {
        if !scope.intersects(sync_scope) {
            return;
        }
        let pal = c.palette();
        let (cfg, themes) = c.with_model(|m| (m.config.clone(), m.icon_themes.clone()));

        preview.sync(pal, &cfg, c.preview_icons(5));

        if !scope.intersects(ChangeScope::CONFIG.union(ChangeScope::THEME_MODE)) {
            return;
        }

        for &(idx, ref btn) in &preset_buttons {
            if let Some(pr) = PRESETS.get(idx) {
                if pr.matches(&cfg.theme) {
                    btn.add_css_class("selected");
                } else {
                    btn.remove_css_class("selected");
                }
            }
        }

        icon_size_row.sync(
            c,
            cfg.icon_size.clamp(16, 128),
            &NumericField::IconSize.format_input(&cfg),
            true,
            pal,
        );
        tp_sync.sync(&cfg.icon_theme, &themes, pal);
        sync_entry_if_unfocused(c, &fallback_entry, &cfg.icon_fallback);
        sync_entry_if_unfocused(c, &font_family_entry, &cfg.font_family);
        font_weight_row.set_selected(c, cfg.font_weight);

        border_row.sync(
            c,
            cfg.theme.border_width.min(6),
            &NumericField::BorderWidth.format_input(&cfg),
            true,
            pal,
        );
        radius_row.sync(
            c,
            cfg.theme.radius.min(32),
            &NumericField::Radius.format_input(&cfg),
            true,
            pal,
        );

        let exp = *expanded_sync.borrow();
        for cw in &color_rows {
            let col = cw.field.get(&cfg.theme);
            *cw.swatch_col.borrow_mut() = (to_gdk_rgba(col), pal, exp == Some(cw.field));
            cw.swatch_area.queue_draw();
            if exp == Some(cw.field) {
                cw.swatch_btn.add_css_class("expanded");
            } else {
                cw.swatch_btn.remove_css_class("expanded");
            }
            if !cw.hex_entry.has_focus() {
                let hex = col.to_hex_string();
                c.with_syncing(|| {
                    cw.hex_entry.remove_css_class("invalid");
                    if cw.hex_entry.text().as_str() != hex {
                        cw.hex_entry.set_text(&hex);
                    }
                });
            }
            cw.r_slider
                .sync(col.r, pal, Some(gdk::RGBA::new(0.95, 0.38, 0.42, 1.0)));
            cw.g_slider
                .sync(col.g, pal, Some(gdk::RGBA::new(0.42, 0.85, 0.56, 1.0)));
            cw.b_slider
                .sync(col.b, pal, Some(gdk::RGBA::new(0.42, 0.70, 0.98, 1.0)));
            cw.a_slider.sync(col.a, pal, Some(pal.primary));
        }
    });

    // Escape key helper closes open theme picker or expanded color drawer cleanly
    let tp_esc = theme_picker;
    let exp_esc = Rc::clone(&expanded_field);
    let close_drawers: Box<dyn Fn() -> bool> = Box::new(move || {
        if tp_esc.is_open() {
            tp_esc.close();
            return true;
        }
        let had_color = exp_esc.borrow_mut().take().is_some();
        if had_color {
            for r in row_map.borrow().values() {
                r.set_reveal_child(false);
            }
            for b in swatch_btn_map.borrow().values() {
                b.remove_css_class("expanded");
            }
            return true;
        }
        false
    });

    (root, close_drawers)
}
