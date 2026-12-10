//! Page 4: Launcher Button, Hover Highlights, Workspace Menu Count, and Compositor Backend.

use gtk4::prelude::*;
use snappy_core::config::{LauncherPos, WmKind};

use crate::controller::{AppController, ChangeScope};
use crate::icons::UiIcon;
use crate::model::{DockStatus, NumericField};
use crate::widgets::m3_segmented::SegmentedRow;
use crate::widgets::m3_slider::SliderRowU32;
use crate::widgets::{
    action_row, info_banner, pref_group, sync_entry_if_unfocused, text_row, toggle_row,
};

const LAUNCHER_PRESETS: &[&str] = &["fuzzel", "rofi -show drun", "wofi --show drun", "walker"];

/// Builds Page 4 (`Launcher & System`) and subscribes to `CONFIG | STATUS | THEME_MODE`.
pub fn build(ctrl: &AppController) -> gtk4::Box {
    let p = ctrl.palette();
    let (cfg, dock_status) = ctrl.with_model(|m| (m.config.clone(), m.dock_status.clone()));

    // 1. Launcher Group
    let pos_row = SegmentedRow::new(
        ctrl,
        "Launcher Position",
        "Placement relative to dock app icons",
        &[
            ("Start", LauncherPos::Start),
            ("End", LauncherPos::End),
            ("Hidden", LauncherPos::None),
        ],
        cfg.launcher_pos,
        {
            let c = ctrl.clone();
            move |pos| c.mutate_config(|m| m.config.launcher_pos = pos)
        },
    );

    let (cmd_row, cmd_entry) = text_row(
        ctrl,
        "Launcher Command",
        "Shell command spawned detached when clicked",
        "fuzzel",
        &cfg.launcher_cmd,
        220,
        {
            let c = ctrl.clone();
            move |val| c.mutate_config(|m| m.config.launcher_cmd = val)
        },
    );

    let chips_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    chips_box.set_valign(gtk4::Align::Center);
    let mut chip_btns: Vec<(&'static str, gtk4::Button)> =
        Vec::with_capacity(LAUNCHER_PRESETS.len());
    for &preset_cmd in LAUNCHER_PRESETS {
        let btn = gtk4::Button::with_label(preset_cmd);
        btn.add_css_class("chip-btn");
        if cfg.launcher_cmd.trim() == preset_cmd {
            btn.add_css_class("selected");
        }
        let c = ctrl.clone();
        btn.connect_clicked(move |_| {
            c.mutate_config(|m| m.config.launcher_cmd = preset_cmd.to_string());
        });
        chips_box.append(&btn);
        chip_btns.push((preset_cmd, btn));
    }
    let (presets_row, _) = action_row(
        "Quick Launcher Presets",
        "Fill common Wayland application launchers in one click",
        &chips_box,
    );

    let dots_btn = gtk4::Button::with_label("dots");
    dots_btn.add_css_class("chip-btn");
    let is_dots_init = cfg.launcher_icon.trim().eq_ignore_ascii_case("dots")
        || cfg.launcher_icon.trim().is_empty();
    if is_dots_init {
        dots_btn.add_css_class("selected");
    }
    {
        let c = ctrl.clone();
        dots_btn.connect_clicked(move |_| {
            c.mutate_config(|m| m.config.launcher_icon = "dots".to_string());
        });
    }

    let glyph_entry = gtk4::Entry::new();
    glyph_entry.set_placeholder_text(Some("dots or Nerd glyph"));
    glyph_entry.set_text(&cfg.launcher_icon);
    glyph_entry.set_width_request(160);
    glyph_entry.add_css_class("text-entry");
    {
        let c = ctrl.clone();
        glyph_entry.connect_changed(move |e| {
            if !c.is_syncing() {
                let val = e.text().to_string();
                c.mutate_config(|m| m.config.launcher_icon = val);
            }
        });
    }

    let glyph_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    glyph_box.set_valign(gtk4::Align::Center);
    glyph_box.append(&dots_btn);
    glyph_box.append(&glyph_entry);
    let (icon_row, _) = action_row(
        "Launcher Icon",
        "Use 'dots' for the built-in 9-dot grid or paste a Nerd Font glyph",
        &glyph_box,
    );

    let glyph_size_row = SliderRowU32::for_field(
        ctrl,
        NumericField::LauncherIconSize,
        "Launcher Glyph Size",
        "0 = auto-size relative to IconSize (custom glyph only)",
        0..=96,
        2,
        Some("Auto"),
        true,
        cfg.launcher_icon_size.min(96),
        |m, sz| m.config.launcher_icon_size = sz.min(96),
    );

    let (launcher_group, _) = pref_group(
        "Launcher Button",
        "Configure where the app launcher appears, what it runs, and how it renders.",
        &[
            pos_row.widget().upcast_ref(),
            cmd_row.upcast_ref(),
            presets_row.upcast_ref(),
            icon_row.upcast_ref(),
            glyph_size_row.widget().upcast_ref(),
        ],
    );

    // 2. Highlights & Context Menu Group
    let (icon_hover_row, icon_hover_switch) = toggle_row(
        ctrl,
        "App Icon Hover Highlight",
        "Draw a subtle rounded pill behind hovered application icons",
        cfg.icon_hover_bg,
        {
            let c = ctrl.clone();
            move |enabled| c.mutate_config(|m| m.config.icon_hover_bg = enabled)
        },
    );

    let (launcher_hover_row, launcher_hover_switch) = toggle_row(
        ctrl,
        "Launcher Hover Highlight",
        "Draw a background highlight behind the launcher button",
        cfg.launcher_hover_bg,
        {
            let c = ctrl.clone();
            move |enabled| c.mutate_config(|m| m.config.launcher_hover_bg = enabled)
        },
    );

    let launcher_bg_size_row = SliderRowU32::for_field(
        ctrl,
        NumericField::LauncherHoverBgSize,
        "Launcher Highlight Size",
        "0 = auto-fit around the launcher cell",
        0..=96,
        2,
        Some("Auto"),
        cfg.launcher_hover_bg,
        cfg.launcher_hover_bg_size.min(96),
        |m, sz| m.config.launcher_hover_bg_size = sz.min(96),
    );

    let ws_count_row = SliderRowU32::for_field(
        ctrl,
        NumericField::WorkspaceCount,
        "Workspace Count in Menu",
        "Number of workspaces listed in right-click 'Move to Workspace'",
        1..=20,
        1,
        None,
        true,
        cfg.workspace_count.clamp(1, 20),
        |m, count| m.config.workspace_count = count.clamp(1, 20),
    );

    let (interaction_group, _) = pref_group(
        "Highlights & Context Menu",
        "Control hover feedback pills and right-click workspace list.",
        &[
            icon_hover_row.upcast_ref(),
            launcher_hover_row.upcast_ref(),
            launcher_bg_size_row.widget().upcast_ref(),
            ws_count_row.widget().upcast_ref(),
        ],
    );

    // 3. Compositor & Runtime Control Group
    let wm_row = SegmentedRow::new(
        ctrl,
        "WM Backend",
        "Auto-detect compositor or lock to Hyprland IPC",
        &[("Auto", WmKind::Auto), ("Hyprland", WmKind::Hyprland)],
        if cfg.wm == WmKind::Hyprland {
            WmKind::Hyprland
        } else {
            WmKind::Auto
        },
        {
            let c = ctrl.clone();
            move |wm| c.mutate_config(|m| m.config.wm = wm)
        },
    );

    let reload_btn = gtk4::Button::with_label("Reload");
    reload_btn.add_css_class("tonal-pill");
    {
        let c = ctrl.clone();
        reload_btn.connect_clicked(move |_| c.reload_dock());
    }

    let toggle_btn = gtk4::Button::with_label("Toggle");
    toggle_btn.add_css_class("tonal-pill");
    {
        let c = ctrl.clone();
        toggle_btn.connect_clicked(move |_| c.toggle_dock_visibility());
    }

    let start_btn = gtk4::Button::with_label("Start Dock");
    start_btn.add_css_class("primary-pill");
    {
        let c = ctrl.clone();
        start_btn.connect_clicked(move |_| c.start_dock());
    }

    let ipc_actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    ipc_actions.set_valign(gtk4::Align::Center);
    ipc_actions.append(&reload_btn);
    ipc_actions.append(&toggle_btn);
    ipc_actions.append(&start_btn);

    let (ipc_row, ipc_sub_lbl) = action_row("Live Control Socket", "", &ipc_actions);
    let sync_ipc_row = |status: &DockStatus| {
        let running = matches!(status, DockStatus::Running(_));
        reload_btn.set_visible(running);
        toggle_btn.set_visible(running);
        start_btn.set_visible(!running);
        let sub = match status {
            DockStatus::Running(info) => info.as_str(),
            DockStatus::NotRunning => "Snappy Dock is not running yet",
            DockStatus::Error(err) => err.as_str(),
        };
        ipc_sub_lbl.set_text(sub);
    };
    sync_ipc_row(&dock_status);

    let (wm_info_box, wm_info_icon) = info_banner(
        "Non-Hyprland WM backends (Sway / Niri / MangoWC) are planned next; Hyprland IPC is active.",
        p,
    );
    let wm_info_rev = gtk4::Revealer::new();
    wm_info_rev.set_transition_type(gtk4::RevealerTransitionType::SlideDown);
    wm_info_rev.set_reveal_child(!matches!(cfg.wm, WmKind::Auto | WmKind::Hyprland));
    wm_info_rev.set_child(Some(&wm_info_box));

    let (system_group, _) = pref_group(
        "Compositor & Runtime Control",
        "Hyprland Socket1/Socket2 integration and live control socket actions.",
        &[
            wm_row.widget().upcast_ref(),
            ipc_row.upcast_ref(),
            wm_info_rev.upcast_ref(),
        ],
    );

    let root = gtk4::Box::new(gtk4::Orientation::Vertical, 20);
    root.set_hexpand(true);
    root.append(&launcher_group);
    root.append(&interaction_group);
    root.append(&system_group);

    ctrl.connect_changed(move |c, scope| {
        if !scope.intersects(
            ChangeScope::CONFIG
                .union(ChangeScope::STATUS)
                .union(ChangeScope::THEME_MODE),
        ) {
            return;
        }
        let pal = c.palette();
        let (cfg, status) = c.with_model(|m| (m.config.clone(), m.dock_status.clone()));

        let running = matches!(status, DockStatus::Running(_));
        reload_btn.set_visible(running);
        toggle_btn.set_visible(running);
        start_btn.set_visible(!running);
        ipc_sub_lbl.set_text(match &status {
            DockStatus::Running(info) => info.as_str(),
            DockStatus::NotRunning => "Snappy Dock is not running yet",
            DockStatus::Error(err) => err.as_str(),
        });

        if !scope.intersects(ChangeScope::CONFIG.union(ChangeScope::THEME_MODE)) {
            return;
        }

        pos_row.set_selected(c, cfg.launcher_pos);
        sync_entry_if_unfocused(c, &cmd_entry, &cfg.launcher_cmd);
        for &(cmd, ref btn) in &chip_btns {
            if cfg.launcher_cmd.trim() == cmd {
                btn.add_css_class("selected");
            } else {
                btn.remove_css_class("selected");
            }
        }

        sync_entry_if_unfocused(c, &glyph_entry, &cfg.launcher_icon);
        let is_dots = cfg.launcher_icon.trim().eq_ignore_ascii_case("dots")
            || cfg.launcher_icon.trim().is_empty();
        if is_dots {
            dots_btn.add_css_class("selected");
        } else {
            dots_btn.remove_css_class("selected");
        }

        glyph_size_row.sync(
            c,
            cfg.launcher_icon_size.min(96),
            &NumericField::LauncherIconSize.format_input(&cfg),
            true,
            pal,
        );

        icon_hover_switch.set_palette(pal);
        launcher_hover_switch.set_palette(pal);
        if icon_hover_switch.is_active() != cfg.icon_hover_bg {
            icon_hover_switch.set_active(cfg.icon_hover_bg);
        }
        if launcher_hover_switch.is_active() != cfg.launcher_hover_bg {
            launcher_hover_switch.set_active(cfg.launcher_hover_bg);
        }

        launcher_bg_size_row.sync(
            c,
            cfg.launcher_hover_bg_size.min(96),
            &NumericField::LauncherHoverBgSize.format_input(&cfg),
            cfg.launcher_hover_bg,
            pal,
        );
        ws_count_row.sync(
            c,
            cfg.workspace_count.clamp(1, 20),
            &NumericField::WorkspaceCount.format_input(&cfg),
            true,
            pal,
        );

        wm_row.set_selected(
            c,
            if cfg.wm == WmKind::Hyprland {
                WmKind::Hyprland
            } else {
                WmKind::Auto
            },
        );
        wm_info_rev.set_reveal_child(!matches!(cfg.wm, WmKind::Auto | WmKind::Hyprland));
        UiIcon::Info.apply_to(&wm_info_icon, pal.info);
    });

    root
}
