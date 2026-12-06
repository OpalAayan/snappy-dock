//! Snappy Dock graphical settings application (`snappy-settings`).
//!
//! Native GTK4 (`v4_14` GSK GPU renderer) styled in Material 3 Charcoal-Lavender Dark/Light
//! CSS with hardware-clipped custom GPU canvases and 0% idle CPU.

mod canvas;
mod controller;
mod icons;
mod model;
mod pages;
mod presets;
mod theme;
mod widgets;
mod window;

use std::io;

use gtk4::glib;
use gtk4::prelude::*;
use tracing_subscriber::EnvFilter;

fn init_logging() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        EnvFilter::new("warn,snappy_settings=info,snappy_core=warn,usvg=error,resvg=error")
    });
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(io::stderr)
        .without_time()
        .with_target(false)
        .try_init();
}

fn main() -> glib::ExitCode {
    // Prefer GTK4's GL renderer over Vulkan/deprecated `ngl` when not overridden,
    // avoiding slow Vulkan/dGPU wakeups and ~2s shader init on hybrid Intel+NVIDIA systems.
    let gsk_override = match std::env::var_os("GSK_RENDERER") {
        None => true,
        Some(v) => v == "ngl",
    };
    if gsk_override {
        // SAFETY: Called once at the start of `main()` before spawning threads or initializing GTK.
        unsafe {
            std::env::set_var("GSK_RENDERER", "gl");
        }
    }

    init_logging();

    let app = gtk4::Application::builder()
        .application_id("dev.snappydock.settings")
        .build();

    app.connect_activate(|app| {
        if let Some(existing) = app.active_window() {
            existing.present();
        } else {
            window::build_and_present(app);
        }
    });

    app.run()
}
