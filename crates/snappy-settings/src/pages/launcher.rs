//! Page 4: Launcher Button, Hover Highlights, Workspace Menu Count, and Compositor Backend.

use iced::widget::{button, column, row, text};
use iced::{Alignment, Element, Length, Padding};
use snappy_core::config::{LauncherPos, WmKind};

use crate::app::{DockStatus, Message, SettingsApp};
use crate::theme::{Palette, chip_button, primary_pill_button, tonal_pill_button};
use crate::widgets::{
    action_row, info_banner, pref_group, segmented_row, slider_row_u32, text_row, toggle_row,
};

const LAUNCHER_PRESETS: &[&str] = &["fuzzel", "rofi -show drun", "wofi --show drun", "walker"];

/// Renders the Launcher & System settings page.
pub fn view<'a>(app: &'a SettingsApp, p: Palette) -> Element<'a, Message> {
    let cfg = &app.config;

    let mut chips = row![].spacing(6).align_y(Alignment::Center);
    for &cmd in LAUNCHER_PRESETS {
        let selected = cfg.launcher_cmd.trim() == cmd;
        chips = chips.push(
            button(text(cmd).size(11.5))
                .padding(Padding::from([5, 10]))
                .on_press(Message::SetLauncherCmd(cmd.to_string()))
                .style(move |t, s| chip_button(p, selected)(t, s)),
        );
    }

    let glyph_controls = row![
        button(text("dots").size(11.5))
            .padding(Padding::from([5, 10]))
            .on_press(Message::SetLauncherIcon("dots".to_string()))
            .style(move |t, s| {
                let is_dots = cfg.launcher_icon.trim().eq_ignore_ascii_case("dots")
                    || cfg.launcher_icon.trim().is_empty();
                chip_button(p, is_dots)(t, s)
            }),
        iced::widget::text_input("dots or Nerd glyph", &cfg.launcher_icon)
            .on_input(Message::SetLauncherIcon)
            .padding(Padding::from([7, 11]))
            .size(13)
            .width(Length::Fixed(160.0))
            .style(move |t, s| crate::theme::text_input_style(p, false)(t, s)),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let launcher_group = pref_group(
        p,
        "Launcher Button",
        "Configure where the app launcher appears, what it runs, and how it renders.",
        vec![
            segmented_row(
                p,
                "Launcher Position",
                "Placement relative to dock app icons",
                &[
                    ("Start", LauncherPos::Start),
                    ("End", LauncherPos::End),
                    ("Hidden", LauncherPos::None),
                ],
                cfg.launcher_pos,
                Message::SetLauncherPos,
            ),
            text_row(
                p,
                "Launcher Command",
                "Shell command spawned detached when clicked",
                "fuzzel",
                &cfg.launcher_cmd,
                false,
                220.0,
                Message::SetLauncherCmd,
            ),
            action_row(
                p,
                "Quick Launcher Presets",
                "Fill common Wayland application launchers in one click",
                chips,
            ),
            action_row(
                p,
                "Launcher Icon",
                "Use 'dots' for the built-in 9-dot grid or paste a Nerd Font glyph",
                glyph_controls,
            ),
            slider_row_u32(
                p,
                "Launcher Glyph Size",
                "0 = auto-size relative to IconSize (custom glyph only)",
                0..=96,
                2,
                cfg.launcher_icon_size.min(96),
                if cfg.launcher_icon_size == 0 {
                    "Auto".to_string()
                } else {
                    format!("{} px", cfg.launcher_icon_size)
                },
                true,
                Message::SetLauncherIconSize,
            ),
        ],
    );

    let interaction_group = pref_group(
        p,
        "Highlights & Context Menu",
        "Control hover feedback pills and right-click workspace list.",
        vec![
            toggle_row(
                p,
                "App Icon Hover Highlight",
                "Draw a subtle rounded pill behind hovered application icons",
                cfg.icon_hover_bg,
                Message::SetIconHoverBg,
            ),
            toggle_row(
                p,
                "Launcher Hover Highlight",
                "Draw a background highlight behind the launcher button",
                cfg.launcher_hover_bg,
                Message::SetLauncherHoverBg,
            ),
            slider_row_u32(
                p,
                "Launcher Highlight Size",
                "0 = auto-fit around the launcher cell",
                0..=96,
                2,
                cfg.launcher_hover_bg_size.min(96),
                if cfg.launcher_hover_bg_size == 0 {
                    "Auto".to_string()
                } else {
                    format!("{} px", cfg.launcher_hover_bg_size)
                },
                cfg.launcher_hover_bg,
                Message::SetLauncherHoverBgSize,
            ),
            slider_row_u32(
                p,
                "Workspace Count in Menu",
                "Number of workspaces listed in right-click 'Move to Workspace'",
                1..=20,
                1,
                cfg.workspace_count.clamp(1, 20),
                format!("{}", cfg.workspace_count.clamp(1, 20)),
                true,
                Message::SetWorkspaceCount,
            ),
        ],
    );

    let dock_controls: Element<'a, Message> = match &app.dock_status {
        DockStatus::Running(_) => row![
            button(text("Reload").size(12).color(p.text))
                .padding(Padding::from([6, 12]))
                .on_press(Message::ReloadDock)
                .style(move |t, s| tonal_pill_button(p)(t, s)),
            button(text("Toggle").size(12).color(p.text))
                .padding(Padding::from([6, 12]))
                .on_press(Message::ToggleDockVisibility)
                .style(move |t, s| tonal_pill_button(p)(t, s)),
        ]
        .spacing(8)
        .into(),
        _ => button(text("Start Dock").size(12).color(p.on_primary))
            .padding(Padding::from([6, 14]))
            .on_press(Message::StartDock)
            .style(move |t, s| primary_pill_button(p, false)(t, s))
            .into(),
    };

    let status_sub = match &app.dock_status {
        DockStatus::Running(info) => info.as_str(),
        DockStatus::NotRunning => "Snappy Dock is not running yet",
        DockStatus::Error(err) => err.as_str(),
    };

    let mut sys_rows = vec![
        segmented_row(
            p,
            "WM Backend",
            "Auto-detect compositor or lock to Hyprland IPC",
            &[("Auto", WmKind::Auto), ("Hyprland", WmKind::Hyprland)],
            if cfg.wm == WmKind::Hyprland {
                WmKind::Hyprland
            } else {
                WmKind::Auto
            },
            Message::SetWmKind,
        ),
        action_row(p, "Live Control Socket", status_sub, dock_controls),
    ];
    if !matches!(cfg.wm, WmKind::Auto | WmKind::Hyprland) {
        sys_rows.push(info_banner(
            p,
            "Non-Hyprland WM backends (Sway / Niri / MangoWC) are planned next; Hyprland IPC is active.",
        ));
    }

    let system_group = pref_group(
        p,
        "Compositor & Runtime Control",
        "Hyprland Socket1/Socket2 integration and live control socket actions.",
        sys_rows,
    );

    column![launcher_group, interaction_group, system_group]
        .spacing(20)
        .width(Length::Fill)
        .into()
}
