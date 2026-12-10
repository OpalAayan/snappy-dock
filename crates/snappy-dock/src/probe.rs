//! Phase 1 diagnostic `--dump-state` and `--once` CLI probe.

use std::fmt;
use std::io::{self, Write};
use std::os::fd::RawFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use snappy_core::config::{DockConfig, DockMode, default_config_path};
use snappy_core::state::{DockState, default_pinned_path};
use snappy_core::wm_types::WmEvent;
use snappy_icons::{IconCache, IconFormat};
use snappy_wm::{HyprlandBackend, WmBackend, WmError};

use crate::app::load_config_with_warnings;

fn compute_probe_target_px(cfg: &DockConfig, state: &DockState) -> u32 {
    let max_scale = if cfg.mode == DockMode::Snappy {
        1.0 + cfg.magnification.clamp(0.0, 2.0)
    } else {
        1.0
    };
    let output_scale = state
        .monitors
        .iter()
        .find(|m| m.focused)
        .or_else(|| state.monitors.first())
        .map(|m| m.scale)
        .unwrap_or(1.0);

    IconCache::target_pixel_size(cfg.icon_size, max_scale, output_scale)
}

fn write_line_safe(out: &mut impl Write, args: fmt::Arguments<'_>) -> io::Result<bool> {
    match writeln!(out, "{args}") {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::BrokenPipe => Ok(false),
        Err(err) => Err(err),
    }
}

macro_rules! probe_ln {
    ($out:expr $(,)?) => {
        if !write_line_safe($out, format_args!(""))? {
            return Ok(false);
        }
    };
    ($out:expr, $($arg:tt)+) => {
        if !write_line_safe($out, format_args!($($arg)+))? {
            return Ok(false);
        }
    };
}

fn print_state_dump(
    cfg: &DockConfig,
    state: &DockState,
    cache: &mut IconCache,
    reason: &str,
) -> io::Result<bool> {
    let target_px = compute_probe_target_px(cfg, state);
    let items = state.dock_items();

    let stdout = io::stdout();
    let mut out = stdout.lock();

    probe_ln!(&mut out, "=== Snappy Dock State ({reason}) ===");
    probe_ln!(
        &mut out,
        "Config: mode={:?} pos={:?} icon_size={} theme={:?} target_px={}",
        cfg.mode,
        cfg.position,
        cfg.icon_size,
        cfg.icon_theme,
        target_px
    );
    probe_ln!(
        &mut out,
        "Focus: monitor={} workspace={} active_window={}",
        state.active_monitor.as_deref().unwrap_or("-"),
        state
            .active_workspace_id
            .map(|id| id.to_string())
            .unwrap_or_else(|| "-".to_string()),
        state.active_window_id.as_deref().unwrap_or("-"),
    );
    for mon in &state.monitors {
        probe_ln!(
            &mut out,
            "  Monitor {} (id={}): {}x{}+{}+{} scale={:.2} ws={} focused={}",
            mon.name,
            mon.id,
            mon.width,
            mon.height,
            mon.x,
            mon.y,
            mon.scale,
            mon.active_workspace_id,
            mon.focused
        );
    }

    probe_ln!(&mut out, "DockItems ({}):", items.len());
    for (idx, item) in items.iter().enumerate() {
        let icon_summary = match cache.get_for_class(&item.class_name, target_px) {
            Some(cached) => {
                let fmt = match cached.format {
                    IconFormat::Svg => "svg",
                    IconFormat::Png => "png",
                };
                format!(
                    "icon={} ({fmt}, {}x{} px) -> {}",
                    cached.icon_name,
                    cached.pixmap.width(),
                    cached.pixmap.height(),
                    cached.path.display()
                )
            }
            None => "icon=<unresolved>".to_string(),
        };

        probe_ln!(
            &mut out,
            "  [{idx}] class={:?} pinned={} running={} active={} title={:?} | {icon_summary}",
            item.class_name,
            item.is_pinned,
            item.instance_count(),
            item.is_active,
            item.title,
        );

        for win in &item.instances {
            probe_ln!(
                &mut out,
                "      win={} ws={} mon={} rect=({},{},{},{}) mapped={} hidden={} float={} fs={} active={}",
                win.id,
                win.workspace_id,
                win.monitor,
                win.x,
                win.y,
                win.w,
                win.h,
                win.mapped,
                win.hidden,
                win.floating,
                win.fullscreen,
                win.active
            );
        }
    }
    probe_ln!(
        &mut out,
        "IconCache rasterize_count={}",
        cache.rasterize_count()
    );
    probe_ln!(&mut out);

    Ok(true)
}

fn poll_fd(fd: RawFd, timeout_ms: i32) -> io::Result<bool> {
    let mut pfd = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: `pfd` is a valid stack-allocated pollfd struct of length 1.
    let rc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
    if rc < 0 {
        let err = io::Error::last_os_error();
        if err.kind() == io::ErrorKind::Interrupted {
            return Ok(false);
        }
        return Err(err);
    }
    Ok(rc > 0 && (pfd.revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR)) != 0)
}

/// Runs the `--dump-state` / `--once` diagnostic probe against Hyprland IPC.
pub fn run_probe(
    once: bool,
    shutdown_requested: &AtomicBool,
    install_signals: fn(),
) -> Result<(), String> {
    let cfg = load_config_with_warnings(default_config_path().as_ref());

    let mut state = DockState::new();
    if let Some(pinned_path) = default_pinned_path()
        && let Err(err) = state.load_pinned_from_path(&pinned_path)
    {
        tracing::warn!("Failed to load {}: {err}", pinned_path.display());
    }

    let mut backend =
        HyprlandBackend::connect().map_err(|e| format!("failed to connect to Hyprland: {e}"))?;
    let initial_snap = backend
        .snapshot()
        .map_err(|e| format!("failed to fetch initial snapshot: {e}"))?;
    state.apply_snapshot(initial_snap);

    let mut icon_cache = IconCache::from_config(&cfg);
    match print_state_dump(&cfg, &state, &mut icon_cache, "initial") {
        Ok(true) => {}
        Ok(false) => return Ok(()),
        Err(err) => return Err(format!("stdout write error: {err}")),
    }

    if once {
        return Ok(());
    }

    install_signals();
    match write_line_safe(
        &mut io::stdout().lock(),
        format_args!("Listening for Hyprland events (Ctrl+C to exit)..."),
    ) {
        Ok(true) => {}
        Ok(false) => return Ok(()),
        Err(err) => return Err(format!("stdout write error: {err}")),
    }

    while !shutdown_requested.load(Ordering::Relaxed) {
        let Some(fd) = backend.event_fd() else {
            thread::sleep(Duration::from_millis(250));
            if let Err(err) = backend.reconnect_events() {
                tracing::warn!("Socket2 reconnect failed: {err}");
            } else if let Ok(snap) = backend.snapshot()
                && state.apply_snapshot(snap)
            {
                match print_state_dump(&cfg, &state, &mut icon_cache, "reconnected") {
                    Ok(true) => {}
                    Ok(false) => return Ok(()),
                    Err(err) => return Err(format!("stdout write error: {err}")),
                }
            }
            continue;
        };

        let ready = match poll_fd(fd, 250) {
            Ok(r) => r,
            Err(err) => {
                tracing::warn!("poll(Socket2) failed: {err}");
                continue;
            }
        };
        if !ready {
            continue;
        }

        let events = match backend.read_events() {
            Ok(evs) => evs,
            Err(WmError::NotConnected) => {
                tracing::warn!("Hyprland Socket2 disconnected; reconnecting");
                let _ = backend.reconnect_events();
                continue;
            }
            Err(err) => {
                tracing::warn!("Socket2 read error: {err}");
                continue;
            }
        };

        let mut needs_resync = false;
        let mut changed = false;
        for ev in &events {
            if matches!(ev, WmEvent::NeedsResync) {
                needs_resync = true;
            } else if state.apply_event(ev) {
                changed = true;
            }
        }

        if needs_resync
            && let Ok(snap) = backend.snapshot()
            && state.apply_snapshot(snap)
        {
            changed = true;
        }

        if changed {
            match print_state_dump(&cfg, &state, &mut icon_cache, "event") {
                Ok(true) => {}
                Ok(false) => return Ok(()),
                Err(err) => return Err(format!("stdout write error: {err}")),
            }
        }
    }

    Ok(())
}
