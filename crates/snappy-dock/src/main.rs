//! Snappy Dock binary entrypoint.
//!
//! Default mode runs the Wayland `wlr-layer-shell` dock driven by a single-threaded
//! `calloop` event loop (`WaylandSource` + Hyprland Socket2 + `inotify` watcher +
//! self-pipe signal handler, VSync `wl_surface.frame` springs, zero idle wakeups).

mod app;
mod cli;
mod probe;

use std::cell::RefCell;
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::time::Duration;

use calloop::channel;
use calloop::generic::Generic;
use calloop::timer::{TimeoutAction, Timer};
use calloop::{EventLoop, Interest, LoopHandle, Mode, PostAction, RegistrationToken};
use calloop_wayland_source::WaylandSource;
use snappy_core::config::default_config_path;
use snappy_core::state::{DockState, default_pinned_path};
use snappy_wm::{HyprlandBackend, WmBackend, WmError};
use tracing_subscriber::EnvFilter;

use snappy_dock::ipc::{
    ControlBindError, ControlCommand, ControlServer, default_control_socket_path,
};
use snappy_dock::systemd;
use snappy_dock::text::TextEngine;
use snappy_dock::watcher::ConfigWatcher;
use snappy_dock::wayland::WaylandDock;

use crate::app::{DockApp, load_config_with_warnings};
use crate::cli::CliMode;

static SHUTDOWN_REQUESTED: AtomicBool = AtomicBool::new(false);
static RELOAD_REQUESTED: AtomicBool = AtomicBool::new(false);
static SIGNAL_PIPE_WRITE_FD: AtomicI32 = AtomicI32::new(-1);

fn ignore_sigpipe() {
    // SAFETY: `SIG_IGN` is a valid disposition for `SIGPIPE`, preventing broken
    // control-socket client writes from terminating the dock process.
    unsafe {
        let _ = libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }
}

extern "C" fn handle_signal(sig: libc::c_int) {
    match sig {
        libc::SIGHUP => RELOAD_REQUESTED.store(true, Ordering::Release),
        libc::SIGINT | libc::SIGTERM => SHUTDOWN_REQUESTED.store(true, Ordering::Release),
        _ => SHUTDOWN_REQUESTED.store(true, Ordering::Release),
    }

    let fd = SIGNAL_PIPE_WRITE_FD.load(Ordering::Acquire);
    if fd >= 0 {
        let byte: u8 = if sig == libc::SIGHUP { b'R' } else { b'Q' };
        // SAFETY: `write(2)` is async-signal-safe and writes 1 byte to wake `calloop`.
        unsafe {
            let _ = libc::write(fd, (&raw const byte).cast::<libc::c_void>(), 1);
        }
    }
}

unsafe fn install_sigaction_restart(sig: libc::c_int) {
    // SAFETY: Zeroed `sigaction` with `sa_sigaction` pointing to async-signal-safe
    // `handle_signal` and `SA_RESTART` flag.
    unsafe {
        let mut sa: libc::sigaction = std::mem::zeroed();
        sa.sa_sigaction = handle_signal as *const () as libc::sighandler_t;
        sa.sa_flags = libc::SA_RESTART;
        let _ = libc::sigemptyset(&mut sa.sa_mask);
        let _ = libc::sigaction(sig, &sa, std::ptr::null_mut());
    }
}

fn install_signal_handlers() {
    // SAFETY: `handle_signal` only performs atomic stores and an async-signal-safe write(2).
    unsafe {
        install_sigaction_restart(libc::SIGINT);
        install_sigaction_restart(libc::SIGTERM);
        install_sigaction_restart(libc::SIGHUP);
    }
}

fn init_logging(verbosity: u8) {
    let default_level = match verbosity {
        0 => {
            "warn,snappy_dock=info,snappy_wm=info,snappy_core=warn,snappy_icons=warn,usvg=error,resvg=error"
        }
        1 => "info,snappy_core=debug,snappy_wm=debug,snappy_icons=debug,snappy_dock=debug",
        _ => "info,snappy_core=trace,snappy_wm=trace,snappy_icons=trace,snappy_dock=trace",
    };
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(default_level));

    let builder = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(io::stderr)
        .with_target(false);

    if verbosity == 0 {
        let _ = builder.without_time().try_init();
    } else {
        let _ = builder.try_init();
    }
}

struct SignalSelfPipe {
    read_fd: OwnedFd,
    write_fd: OwnedFd,
}

impl SignalSelfPipe {
    fn new() -> io::Result<Self> {
        let mut fds = [0 as libc::c_int; 2];
        // SAFETY: `fds` is a valid 2-element array; `pipe2` initializes both descriptors.
        let rc = unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) };
        if rc < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: Both descriptors are newly opened and exclusively owned here.
        let read_fd = unsafe { OwnedFd::from_raw_fd(fds[0]) };
        // SAFETY: Same as above.
        let write_fd = unsafe { OwnedFd::from_raw_fd(fds[1]) };
        SIGNAL_PIPE_WRITE_FD.store(write_fd.as_raw_fd(), Ordering::Release);

        install_signal_handlers();

        Ok(Self { read_fd, write_fd })
    }

    fn drain(&self) {
        let mut buf = [0u8; 64];
        loop {
            // SAFETY: `read_fd` is valid and non-blocking.
            let n = unsafe {
                libc::read(
                    self.read_fd.as_raw_fd(),
                    buf.as_mut_ptr().cast::<libc::c_void>(),
                    buf.len(),
                )
            };
            if n < 0 {
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                break;
            }
            if n == 0 {
                break;
            }
        }
    }
}

impl Drop for SignalSelfPipe {
    fn drop(&mut self) {
        // Restore default dispositions before invalidating the pipe fd so an
        // in-flight signal cannot invoke `handle_signal` against a closed fd.
        // SAFETY: `SIG_DFL` is always valid for these standard POSIX signals.
        unsafe {
            let _ = libc::signal(libc::SIGINT, libc::SIG_DFL);
            let _ = libc::signal(libc::SIGTERM, libc::SIG_DFL);
            let _ = libc::signal(libc::SIGHUP, libc::SIG_DFL);
        }
        let _ = SIGNAL_PIPE_WRITE_FD.compare_exchange(
            self.write_fd.as_raw_fd(),
            -1,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
    }
}

impl AsFd for SignalSelfPipe {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.read_fd.as_fd()
    }
}

struct NonOwningFd(RawFd);

impl AsFd for NonOwningFd {
    fn as_fd(&self) -> BorrowedFd<'_> {
        // SAFETY: Borrowed exclusively while the owning `HyprlandBackend` lives and the
        // `calloop` source is active; unregistered on disconnect/removal.
        unsafe { BorrowedFd::borrow_raw(self.0) }
    }
}

// ── Calloop wiring for Wayland dock mode ──────────────────────────────────────

type SharedToken = Rc<RefCell<Option<RegistrationToken>>>;

fn apply_dodge_overlaps(dock: &mut WaylandDock<DockApp>) {
    let outputs = dock.output_names();
    let actions = dock.view_mut().refresh_dodge_overlaps(&outputs);
    for (name, action) in actions {
        dock.apply_output_action(&name, action);
    }
}

fn sync_floating_poll_timer(
    handle: &LoopHandle<'static, WaylandDock<DockApp>>,
    dock: &WaylandDock<DockApp>,
    poll_token: &SharedToken,
) {
    let need_poll = dock.view().has_any_floating_on_active_workspaces();
    if !need_poll {
        if let Some(tok) = poll_token.borrow_mut().take() {
            handle.remove(tok);
            tracing::debug!("Stopped Dodge floating-window poll timer (idle)");
        }
        return;
    }

    if poll_token.borrow().is_some() {
        return;
    }

    let token_slot = Rc::clone(poll_token);
    let timer = Timer::from_duration(Duration::from_millis(200));
    match handle.insert_source(timer, move |_, _, dock| {
        if !dock.view().has_any_floating_on_active_workspaces() {
            *token_slot.borrow_mut() = None;
            tracing::debug!("Stopped Dodge floating-window poll timer (idle)");
            return TimeoutAction::Drop;
        }

        match dock.view_mut().backend.snapshot() {
            Ok(snap) => {
                if dock.view_mut().state.apply_snapshot(snap) {
                    dock.view_mut().rebuild_items(false);
                    dock.redraw_all();
                    dock.refresh_active_menu();
                }
                apply_dodge_overlaps(dock);
            }
            Err(err) => {
                tracing::debug!("Floating poll snapshot failed: {err}");
            }
        }

        if dock.view().has_any_floating_on_active_workspaces() {
            TimeoutAction::ToDuration(Duration::from_millis(200))
        } else {
            *token_slot.borrow_mut() = None;
            TimeoutAction::Drop
        }
    }) {
        Ok(tok) => {
            *poll_token.borrow_mut() = Some(tok);
            tracing::debug!("Started 200ms Dodge floating-window poll timer");
        }
        Err(err) => {
            tracing::warn!("Failed to start Dodge floating-window poll timer: {err}");
        }
    }
}

fn register_hypr_socket_source(
    handle: &LoopHandle<'static, WaylandDock<DockApp>>,
    fd: RawFd,
    poll_token: SharedToken,
    hypr_token: SharedToken,
) {
    let source = Generic::new(NonOwningFd(fd), Interest::READ, Mode::Level);
    let handle_clone = handle.clone();
    let hypr_slot = Rc::clone(&hypr_token);
    match handle.insert_source(source, move |_, _, dock| {
        let res = dock.view_mut().handle_hypr_events();
        match res {
            Ok(changed) => {
                if changed {
                    dock.redraw_all();
                    dock.refresh_active_menu();
                }
                apply_dodge_overlaps(dock);
                sync_floating_poll_timer(&handle_clone, dock, &poll_token);
                Ok(PostAction::Continue)
            }
            Err(WmError::NotConnected) => {
                tracing::warn!("Hyprland Socket2 disconnected; scheduling reconnect");
                *hypr_slot.borrow_mut() = None;
                schedule_hypr_reconnect(
                    &handle_clone,
                    Rc::clone(&poll_token),
                    Rc::clone(&hypr_slot),
                );
                Ok(PostAction::Remove)
            }
            Err(err) => {
                tracing::warn!("Hyprland Socket2 read error: {err}");
                if dock.view().backend.event_fd().is_none() {
                    *hypr_slot.borrow_mut() = None;
                    schedule_hypr_reconnect(
                        &handle_clone,
                        Rc::clone(&poll_token),
                        Rc::clone(&hypr_slot),
                    );
                    Ok(PostAction::Remove)
                } else {
                    Ok(PostAction::Continue)
                }
            }
        }
    }) {
        Ok(tok) => {
            *hypr_token.borrow_mut() = Some(tok);
        }
        Err(err) => {
            tracing::error!("Failed to register Hyprland Socket2 source in calloop: {err}");
        }
    }
}

fn schedule_hypr_reconnect(
    handle: &LoopHandle<'static, WaylandDock<DockApp>>,
    poll_token: SharedToken,
    hypr_token: SharedToken,
) {
    let handle_clone = handle.clone();
    let hypr_slot = Rc::clone(&hypr_token);
    let timer = Timer::from_duration(Duration::from_millis(500));
    match handle.insert_source(timer, move |_, _, dock| {
        match dock.view_mut().reconnect_and_resync() {
            Ok(changed) => {
                if changed {
                    dock.redraw_all();
                    dock.refresh_active_menu();
                }
                apply_dodge_overlaps(dock);
                sync_floating_poll_timer(&handle_clone, dock, &poll_token);
                *hypr_slot.borrow_mut() = None;
                if let Some(fd) = dock.view().backend.event_fd() {
                    register_hypr_socket_source(
                        &handle_clone,
                        fd,
                        Rc::clone(&poll_token),
                        Rc::clone(&hypr_slot),
                    );
                }
                TimeoutAction::Drop
            }
            Err(err) => {
                tracing::debug!("Hyprland Socket2 reconnect attempt failed: {err}");
                TimeoutAction::ToDuration(Duration::from_millis(500))
            }
        }
    }) {
        Ok(tok) => {
            *hypr_token.borrow_mut() = Some(tok);
        }
        Err(err) => {
            tracing::error!("Failed to schedule Hyprland reconnect timer: {err}");
        }
    }
}

fn config_affects_icon_cache(
    old: &snappy_core::config::DockConfig,
    new: &snappy_core::config::DockConfig,
) -> bool {
    old.icon_theme != new.icon_theme
        || old.icon_fallback != new.icon_fallback
        || old.icon_overrides != new.icon_overrides
        || old.icon_size != new.icon_size
        || old.mode != new.mode
        || (old.magnification - new.magnification).abs() > 1e-6
}

fn perform_live_reload(
    handle: &LoopHandle<'static, WaylandDock<DockApp>>,
    dock: &mut WaylandDock<DockApp>,
    poll_token: &SharedToken,
    reload_config: bool,
    reload_pinned: bool,
) {
    let mut need_reconfigure = false;
    let mut need_redraw = false;

    if reload_config {
        let new_cfg = load_config_with_warnings(dock.view().config_path.as_ref());
        if new_cfg != dock.view().cfg {
            dock.close_all_popups();
            let view = dock.view_mut();
            if config_affects_icon_cache(&view.cfg, &new_cfg) {
                view.icon_cache.reload_from_config(&new_cfg);
            }
            view.cfg = new_cfg;
            view.rebuild_items(true);
            tracing::info!("Reloaded config.ini live");
            need_reconfigure = true;
        }
    }

    if reload_pinned {
        let view = dock.view_mut();
        if let Some(ref p_path) = view.pinned_path {
            let prev_pinned = view.state.pinned.clone();
            match view.state.load_pinned_from_path(p_path) {
                Ok(count) => {
                    if view.state.pinned != prev_pinned {
                        tracing::info!(count, "Reloaded pinned apps live");
                        view.rebuild_items(false);
                        need_redraw = true;
                    }
                }
                Err(err) => {
                    view.state.pinned = prev_pinned;
                    tracing::warn!("Failed to reload {}: {err}", p_path.display());
                }
            }
        }
    }

    if need_reconfigure {
        dock.reconfigure_all();
        let outputs = dock.output_names();
        let actions = dock.view_mut().sync_all_autohide_modes(&outputs);
        for (name, action) in actions {
            dock.apply_output_action(&name, action);
        }
        sync_floating_poll_timer(handle, dock, poll_token);
    } else if need_redraw {
        dock.redraw_all();
        dock.refresh_active_menu();
        apply_dodge_overlaps(dock);
    }
}

fn run_wayland_dock() -> Result<(), String> {
    ignore_sigpipe();
    SHUTDOWN_REQUESTED.store(false, Ordering::Release);
    RELOAD_REQUESTED.store(false, Ordering::Release);

    let config_path = default_config_path();
    let pinned_path = default_pinned_path();
    match config_path.as_deref() {
        Some(path) if path.is_file() => tracing::info!(
            "snappy-dock {} starting (config: {})",
            env!("CARGO_PKG_VERSION"),
            path.display()
        ),
        _ => tracing::info!(
            "snappy-dock {} starting (using built-in defaults; no config.ini found)",
            env!("CARGO_PKG_VERSION")
        ),
    }

    let cfg = load_config_with_warnings(config_path.as_ref());

    let control_server = ControlServer::bind_default().map_err(|err| match err {
        ControlBindError::AlreadyRunning(_) => {
            "already running (use 'snappy-dock reload' or 'snappy-dock restart')".to_string()
        }
        ControlBindError::Io(e) => format!("control socket error: {e}"),
    })?;

    // Warm up cosmic-text's FontSystem in the background so startup never blocks
    // initial Wayland frame commits or first-hover input events on the main thread.
    let (text_tx, text_rx) = channel::channel::<TextEngine>();
    let mut text_rx = match std::thread::Builder::new()
        .name("snappy-font-init".to_string())
        .spawn(move || {
            let engine = TextEngine::new();
            let _ = text_tx.send(engine);
        }) {
        Ok(_) => Some(text_rx),
        Err(err) => {
            tracing::warn!("Failed to spawn TextEngine warmup thread: {err}");
            None
        }
    };

    let mut state = DockState::new();
    if let Some(ref p_path) = pinned_path
        && let Err(err) = state.load_pinned_from_path(p_path)
    {
        tracing::warn!("Failed to load {}: {err}", p_path.display());
    }

    let mut backend =
        HyprlandBackend::connect().map_err(|e| format!("failed to connect to Hyprland: {e}"))?;
    let initial_snap = backend
        .snapshot()
        .map_err(|e| format!("failed to fetch initial snapshot: {e}"))?;
    state.apply_snapshot(initial_snap);
    tracing::info!(
        "Connected to {} (dispatch={:?}, monitors={}, windows={})",
        backend.name(),
        backend.dispatch_syntax(),
        state.monitors.len(),
        state.windows.len()
    );

    let mut app = DockApp::new(cfg, config_path, pinned_path, state, backend);
    if text_rx.is_some() {
        app.set_text_engine_loading(true);
    }
    let (conn, event_queue, mut dock) = WaylandDock::connect(app)?;

    let mut event_loop: EventLoop<'static, WaylandDock<DockApp>> =
        EventLoop::try_new().map_err(|e| format!("failed to create calloop EventLoop: {e}"))?;
    let handle = event_loop.handle();
    dock.set_loop_handle(handle.clone());

    let poll_token: SharedToken = Rc::new(RefCell::new(None));
    let hypr_token: SharedToken = Rc::new(RefCell::new(None));
    let ipc_token: SharedToken = Rc::new(RefCell::new(None));
    let text_chan_token: SharedToken = Rc::new(RefCell::new(None));

    if let Some(rx) = text_rx.take() {
        let text_handle = handle.clone();
        let text_slot = Rc::clone(&text_chan_token);
        match handle.insert_source(rx, move |event, _, dock| match event {
            channel::Event::Msg(engine) => {
                if let Some(tok) = text_slot.borrow_mut().take() {
                    text_handle.remove(tok);
                }
                tracing::debug!("Background TextEngine initialization finished");
                dock.view_mut().install_text_engine(engine);
                dock.on_text_engine_ready();
            }
            channel::Event::Closed => {
                if let Some(tok) = text_slot.borrow_mut().take() {
                    text_handle.remove(tok);
                }
                dock.view_mut().set_text_engine_loading(false);
            }
        }) {
            Ok(tok) => {
                *text_chan_token.borrow_mut() = Some(tok);
            }
            Err(err) => {
                tracing::warn!("Failed to register TextEngine warmup channel: {err}");
                dock.view_mut().set_text_engine_loading(false);
            }
        }
    }

    sync_floating_poll_timer(&handle, &dock, &poll_token);

    let wayland_token = WaylandSource::new(conn, event_queue)
        .insert(handle.clone())
        .map_err(|e| format!("failed to insert WaylandSource: {e}"))?;

    if let Some(fd) = dock.view().backend.event_fd() {
        register_hypr_socket_source(&handle, fd, Rc::clone(&poll_token), Rc::clone(&hypr_token));
    } else {
        schedule_hypr_reconnect(&handle, Rc::clone(&poll_token), Rc::clone(&hypr_token));
    }

    let watch_handle = handle.clone();
    let watch_poll_token = Rc::clone(&poll_token);
    let watch_token = match ConfigWatcher::from_default_paths() {
        Ok(watcher) => {
            let source = Generic::new(watcher, Interest::READ, Mode::Level);
            match handle.insert_source(source, move |_, watcher, dock| {
                let events = watcher.drain_events();
                perform_live_reload(
                    &watch_handle,
                    dock,
                    &watch_poll_token,
                    events.config_changed,
                    events.pinned_changed,
                );
                Ok(PostAction::Continue)
            }) {
                Ok(tok) => Some(tok),
                Err(err) => {
                    tracing::warn!("Failed to insert ConfigWatcher into calloop: {err}");
                    None
                }
            }
        }
        Err(err) => {
            tracing::warn!("ConfigWatcher unavailable (continuing without live reload): {err}");
            None
        }
    };

    let ipc_handle = handle.clone();
    let ipc_poll_token = Rc::clone(&poll_token);
    let ipc_token_slot = Rc::clone(&ipc_token);
    let ipc_source = Generic::new(control_server, Interest::READ, Mode::Level);
    match handle.insert_source(ipc_source, move |_, server, dock| {
        let mut kill_requested = false;
        server.accept_and_handle(|cmd| match cmd {
            ControlCommand::Status => {
                let n_out = dock.output_names().len();
                format!(
                    "running (pid {}, {}, {:?}, {:?}, autohide={:?}, {} output{}, {} items)",
                    std::process::id(),
                    dock.view().backend.name(),
                    dock.view().cfg.mode,
                    dock.view().cfg.curve,
                    dock.view().cfg.autohide_mode,
                    n_out,
                    if n_out == 1 { "" } else { "s" },
                    dock.view().display_items.len()
                )
            }
            ControlCommand::Reload => {
                tracing::info!("Reload requested via control socket");
                systemd::notify_reloading();
                perform_live_reload(&ipc_handle, dock, &ipc_poll_token, true, true);
                systemd::notify_ready();
                "reloaded".to_string()
            }
            ControlCommand::Toggle => {
                tracing::info!("Toggle visibility requested via control socket");
                dock.close_all_popups();
                let outputs = dock.output_names();
                let actions = dock.view_mut().toggle_all_visibility(&outputs);
                for (name, action) in actions {
                    dock.apply_output_action(&name, action);
                }
                "toggled".to_string()
            }
            ControlCommand::Kill => {
                tracing::info!("Stop requested via control socket");
                dock.close_all_popups();
                dock.request_exit();
                kill_requested = true;
                "stopping".to_string()
            }
        });
        if kill_requested {
            *ipc_token_slot.borrow_mut() = None;
            Ok(PostAction::Remove)
        } else {
            Ok(PostAction::Continue)
        }
    }) {
        Ok(tok) => {
            *ipc_token.borrow_mut() = Some(tok);
        }
        Err(err) => {
            tracing::warn!("Failed to insert ControlServer into calloop: {err}");
        }
    }

    let sig_handle = handle.clone();
    let sig_poll_token = Rc::clone(&poll_token);
    let sig_token = match SignalSelfPipe::new() {
        Ok(sig_pipe) => {
            let source = Generic::new(sig_pipe, Interest::READ, Mode::Level);
            match handle.insert_source(source, move |_, pipe, dock| {
                pipe.drain();
                if RELOAD_REQUESTED.swap(false, Ordering::AcqRel) {
                    tracing::info!("Reload requested via SIGHUP");
                    systemd::notify_reloading();
                    perform_live_reload(&sig_handle, dock, &sig_poll_token, true, true);
                    systemd::notify_ready();
                }
                if SHUTDOWN_REQUESTED.load(Ordering::Acquire) {
                    dock.close_all_popups();
                    dock.request_exit();
                }
                Ok(PostAction::Continue)
            }) {
                Ok(tok) => Some(tok),
                Err(err) => {
                    tracing::warn!("Failed to register signal pipe in calloop: {err}");
                    None
                }
            }
        }
        Err(err) => {
            tracing::warn!("Failed to create signal self-pipe: {err}");
            None
        }
    };

    tracing::info!(
        "Dock ready (mode={:?}, pos={:?}, autohide={:?}, curve={:?}, socket={})",
        dock.view().cfg.mode,
        dock.view().cfg.position,
        dock.view().cfg.autohide_mode,
        dock.view().cfg.curve,
        default_control_socket_path().display()
    );
    systemd::notify_ready();

    let mut loop_error: Option<String> = None;
    while !dock.should_exit() && !SHUTDOWN_REQUESTED.load(Ordering::Acquire) {
        if let Err(err) = event_loop.dispatch(None, &mut dock) {
            if let calloop::Error::IoError(ref io_err) = err
                && io_err.kind() == io::ErrorKind::Interrupted
            {
                continue;
            }
            loop_error = Some(format!("event loop error: {err}"));
            break;
        }
    }

    // Always run full teardown on every exit path (clean quit, SIGTERM, or Wayland disconnect).
    systemd::notify_stopping();
    dock.close_all_popups();

    // Explicitly tear down calloop sources so `ControlServer::drop` (socket unlink),
    // `ConfigWatcher` drop, and timers run immediately even when closures captured `LoopHandle`.
    if let Some(tok) = ipc_token.borrow_mut().take() {
        handle.remove(tok);
    }
    if let Some(tok) = watch_token {
        handle.remove(tok);
    }
    if let Some(tok) = sig_token {
        handle.remove(tok);
    }
    if let Some(tok) = hypr_token.borrow_mut().take() {
        handle.remove(tok);
    }
    if let Some(tok) = poll_token.borrow_mut().take() {
        handle.remove(tok);
    }
    if let Some(tok) = text_chan_token.borrow_mut().take() {
        handle.remove(tok);
    }
    if loop_error.is_none() {
        let _ = event_loop.dispatch(Some(Duration::ZERO), &mut dock);
    }
    handle.remove(wayland_token);

    if let Some(err) = loop_error {
        return Err(err);
    }

    tracing::info!("Exiting cleanly");
    Ok(())
}

fn main() -> ExitCode {
    ignore_sigpipe();

    let opts = match cli::parse_cli_args() {
        Ok(o) => o,
        Err(err) => {
            eprintln!("snappy-dock: {err}");
            eprintln!("Run 'snappy-dock --help' for usage.");
            return ExitCode::FAILURE;
        }
    };

    match opts.mode {
        CliMode::Help => {
            cli::print_help();
            return ExitCode::SUCCESS;
        }
        CliMode::Version => {
            println!("snappy-dock {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        CliMode::ShowConfig => {
            cli::show_config_paths();
            return ExitCode::SUCCESS;
        }
        CliMode::Control(cmd) => return cli::run_control_command(cmd),
        CliMode::Probe { once } => {
            init_logging(opts.verbosity);
            if let Err(err) = probe::run_probe(once, &SHUTDOWN_REQUESTED, install_signal_handlers) {
                eprintln!("snappy-dock: {err}");
                return ExitCode::FAILURE;
            }
            return ExitCode::SUCCESS;
        }
        CliMode::Restart => {
            init_logging(opts.verbosity);
            if let Err(err) = cli::stop_for_restart() {
                eprintln!("snappy-dock: {err}");
                return ExitCode::FAILURE;
            }
        }
        CliMode::ConfigGui => return cli::launch_config_gui(),
        CliMode::RunDock => {
            init_logging(opts.verbosity);
        }
    }

    if let Err(err) = run_wayland_dock() {
        eprintln!("snappy-dock: {err}");
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static SIGNAL_TEST_LOCK: Mutex<()> = Mutex::new(());

    fn read_available_bytes(fd: RawFd) -> Vec<u8> {
        let mut out = Vec::new();
        let mut buf = [0u8; 16];
        loop {
            // SAFETY: `fd` is a valid non-blocking pipe read descriptor.
            let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast::<libc::c_void>(), buf.len()) };
            if n <= 0 {
                break;
            }
            out.extend_from_slice(&buf[..n as usize]);
        }
        out
    }

    #[test]
    fn signal_self_pipe_distinguishes_sighup_reload_and_sigterm_shutdown() {
        let _guard = SIGNAL_TEST_LOCK.lock().expect("lock signal test");
        SHUTDOWN_REQUESTED.store(false, Ordering::Release);
        RELOAD_REQUESTED.store(false, Ordering::Release);

        let pipe = SignalSelfPipe::new().expect("create SignalSelfPipe");
        assert!(SIGNAL_PIPE_WRITE_FD.load(Ordering::Acquire) >= 0);

        handle_signal(libc::SIGHUP);
        assert!(RELOAD_REQUESTED.load(Ordering::Acquire));
        assert!(!SHUTDOWN_REQUESTED.load(Ordering::Acquire));
        assert_eq!(read_available_bytes(pipe.read_fd.as_raw_fd()), vec![b'R']);
        assert!(RELOAD_REQUESTED.swap(false, Ordering::AcqRel));

        handle_signal(libc::SIGTERM);
        assert!(SHUTDOWN_REQUESTED.load(Ordering::Acquire));
        assert!(!RELOAD_REQUESTED.load(Ordering::Acquire));
        assert_eq!(read_available_bytes(pipe.read_fd.as_raw_fd()), vec![b'Q']);

        handle_signal(libc::SIGINT);
        pipe.drain();
        assert!(read_available_bytes(pipe.read_fd.as_raw_fd()).is_empty());

        drop(pipe);
        assert_eq!(SIGNAL_PIPE_WRITE_FD.load(Ordering::Acquire), -1);
        SHUTDOWN_REQUESTED.store(false, Ordering::Release);
        RELOAD_REQUESTED.store(false, Ordering::Release);
    }
}
