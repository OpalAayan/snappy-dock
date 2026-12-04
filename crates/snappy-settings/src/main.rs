//! Snappy Dock graphical settings application (`snappy-settings`).
//!
//! Pure CPU rendering via Iced 0.14 (`tiny-skia` + `wayland` + `smol`), styled in a
//! clean Libadwaita + Material 3 hybrid layout tailored for Hyprland (`decorations: false`,
//! `app_id = "dev.snappydock.settings"`).

mod app;
mod icons;
mod pages;
mod presets;
mod preview;
mod theme;
mod widgets;

use std::io;

use iced::{Size, window};
use tracing_subscriber::EnvFilter;

use crate::app::SettingsApp;

fn init_logging() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        EnvFilter::new("warn,snappy_settings=info,snappy_core=warn,usvg=error,resvg=error,iced_futures=error")
    });
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(io::stderr)
        .without_time()
        .with_target(false)
        .try_init();
}

fn main() -> iced::Result {
    init_logging();

    let win_settings = window::Settings {
        size: Size::new(980.0, 680.0),
        min_size: Some(Size::new(760.0, 540.0)),
        decorations: false,
        resizable: true,
        platform_specific: window::settings::PlatformSpecific {
            application_id: "dev.snappydock.settings".to_string(),
            ..Default::default()
        },
        ..Default::default()
    };

    iced::application(SettingsApp::boot, SettingsApp::update, SettingsApp::view)
        .title("Snappy Dock Settings")
        .theme(SettingsApp::theme)
        .subscription(SettingsApp::subscription)
        .window(win_settings)
        .run()
}
