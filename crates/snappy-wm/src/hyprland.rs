//! Hyprland IPC (Socket1) and event stream (Socket2) backend.

use std::ffi::OsStr;
use std::io::{self, Read, Write};
use std::os::unix::io::{AsRawFd, RawFd};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::thread;
use std::time::Duration;

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer};
use snappy_core::state::{MonitorInfo, WindowInfo, window_ids_match};
use snappy_core::wm_types::{WindowAction, WmCapabilities, WmEvent, WmSnapshot};

use crate::{WmBackend, WmError, launcher};

const SOCKET_IO_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_EVENT_BUFFER_BYTES: usize = 64 * 1024;

/// Hyprland IPC dispatch command syntax detected at startup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DispatchSyntax {
    /// Traditional `dispatch <dispatcher> <args>` syntax.
    Legacy,
    /// Hyprland v0.55+ Lua config provider `dispatch hl.dsp.*` syntax.
    Lua,
}

/// Single command step produced by [`format_dispatch_steps`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DispatchStep {
    pub cmd: String,
    pub sleep_after_ms: u64,
}

/// Resolves Hyprland Socket1 and Socket2 paths from `XDG_RUNTIME_DIR` and
/// `HYPRLAND_INSTANCE_SIGNATURE`.
pub fn resolve_socket_paths(
    xdg_runtime_dir: Option<&OsStr>,
    his: Option<&OsStr>,
) -> Result<(PathBuf, PathBuf), WmError> {
    let his = his
        .filter(|v| !v.is_empty())
        .ok_or(WmError::EnvMissing("HYPRLAND_INSTANCE_SIGNATURE"))?;

    if let Some(xrd) = xdg_runtime_dir.filter(|v| !v.is_empty()) {
        let dir = PathBuf::from(xrd).join("hypr").join(his);
        let socket1 = dir.join(".socket.sock");
        if socket1.exists() {
            return Ok((socket1, dir.join(".socket2.sock")));
        }
    }

    let tmp_dir = PathBuf::from("/tmp/hypr").join(his);
    let tmp_socket1 = tmp_dir.join(".socket.sock");
    if tmp_socket1.exists() {
        return Ok((tmp_socket1, tmp_dir.join(".socket2.sock")));
    }

    Err(WmError::Io(io::Error::new(
        io::ErrorKind::NotFound,
        format!("cannot find Hyprland socket for HIS={}", his.to_string_lossy()),
    )))
}

/// Parses a `vMAJOR.MINOR` token from Hyprland's `version` response (e.g. `v0.57.2` -> `(0, 57)`).
pub fn parse_hyprland_version(resp: &str) -> Option<(u32, u32)> {
    for (idx, _) in resp.match_indices('v') {
        let rest = &resp[idx + 1..];
        let major_len = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
        if major_len == 0 {
            continue;
        }
        let after_major = &rest[major_len..];
        let Some(after_dot) = after_major.strip_prefix('.') else {
            continue;
        };
        let minor_len = after_dot.bytes().take_while(|b| b.is_ascii_digit()).count();
        if minor_len == 0 {
            continue;
        }
        if let (Ok(major), Ok(minor)) = (
            rest[..major_len].parse::<u32>(),
            after_dot[..minor_len].parse::<u32>(),
        ) {
            return Some((major, minor));
        }
    }
    None
}

/// Determines [`DispatchSyntax`] from `version` and optional `status`/`systeminfo` responses.
pub fn detect_dispatch_syntax_from_responses(
    version_resp: &str,
    info_resp: Option<&str>,
) -> DispatchSyntax {
    let Some((major, minor)) = parse_hyprland_version(version_resp) else {
        return DispatchSyntax::Legacy;
    };
    if major == 0 && minor < 55 {
        return DispatchSyntax::Legacy;
    }
    if info_resp.is_some_and(|info| info.to_ascii_lowercase().contains("configprovider: lua")) {
        DispatchSyntax::Lua
    } else {
        DispatchSyntax::Legacy
    }
}

/// Formats a [`WindowAction`] into ordered Hyprland Socket1 dispatch steps.
pub fn format_dispatch_steps(
    syntax: DispatchSyntax,
    action: &WindowAction,
) -> Vec<DispatchStep> {
    match action {
        WindowAction::Focus { id } => match syntax {
            DispatchSyntax::Legacy => vec![
                DispatchStep {
                    cmd: format!("dispatch focuswindow address:{id}"),
                    sleep_after_ms: 5,
                },
                DispatchStep {
                    cmd: "dispatch alterzorder top".to_string(),
                    sleep_after_ms: 0,
                },
            ],
            DispatchSyntax::Lua => vec![
                DispatchStep {
                    cmd: format!("dispatch hl.dsp.focus({{ window = \"address:{id}\" }})"),
                    sleep_after_ms: 0,
                },
                DispatchStep {
                    cmd: format!(
                        "dispatch hl.dsp.window.alter_zorder({{ mode = \"top\", window = \"address:{id}\" }})"
                    ),
                    sleep_after_ms: 0,
                },
                DispatchStep {
                    cmd: "dispatch hl.dsp.focus({ window = \"activewindow\" })".to_string(),
                    sleep_after_ms: 0,
                },
            ],
        },
        WindowAction::Close { id } => match syntax {
            DispatchSyntax::Legacy => vec![DispatchStep {
                cmd: format!("dispatch closewindow address:{id}"),
                sleep_after_ms: 0,
            }],
            DispatchSyntax::Lua => vec![DispatchStep {
                cmd: format!("dispatch hl.dsp.window.close({{ window = \"address:{id}\" }})"),
                sleep_after_ms: 0,
            }],
        },
        WindowAction::ToggleFloat { id } => match syntax {
            DispatchSyntax::Legacy => vec![DispatchStep {
                cmd: format!("dispatch togglefloating address:{id}"),
                sleep_after_ms: 0,
            }],
            DispatchSyntax::Lua => vec![DispatchStep {
                cmd: format!(
                    "dispatch hl.dsp.window.float({{ window = \"address:{id}\", action = \"toggle\" }})"
                ),
                sleep_after_ms: 0,
            }],
        },
        WindowAction::ToggleFullscreen { id } => match syntax {
            DispatchSyntax::Legacy => vec![
                DispatchStep {
                    cmd: format!("dispatch focuswindow address:{id}"),
                    sleep_after_ms: 5,
                },
                DispatchStep {
                    cmd: "dispatch alterzorder top".to_string(),
                    sleep_after_ms: 5,
                },
                DispatchStep {
                    cmd: "dispatch fullscreen".to_string(),
                    sleep_after_ms: 0,
                },
            ],
            DispatchSyntax::Lua => vec![DispatchStep {
                cmd: format!(
                    "dispatch hl.dsp.window.fullscreen({{ window = \"address:{id}\", action = \"toggle\" }})"
                ),
                sleep_after_ms: 0,
            }],
        },
        WindowAction::MoveToWorkspace { id, workspace_id } => match syntax {
            DispatchSyntax::Legacy => vec![DispatchStep {
                cmd: format!("dispatch movetoworkspace {workspace_id},address:{id}"),
                sleep_after_ms: 0,
            }],
            DispatchSyntax::Lua => vec![DispatchStep {
                cmd: format!(
                    "dispatch hl.dsp.window.move({{ workspace = \"{workspace_id}\", window = \"address:{id}\" }})"
                ),
                sleep_after_ms: 0,
            }],
        },
        WindowAction::LaunchCmd { cmd } => vec![DispatchStep {
            cmd: format!("dispatch exec [silent] {cmd}"),
            sleep_after_ms: 0,
        }],
        WindowAction::CloseAll { .. } | WindowAction::LaunchClass { .. } => Vec::new(),
    }
}

// ── JSON snapshot deserialization ───────────────────────────────────────────

#[derive(Debug, Default, Deserialize)]
struct HyprWorkspaceRef {
    #[serde(default)]
    id: i32,
}

#[derive(Debug, Default, Deserialize)]
#[serde(untagged)]
enum HyprMonitorRef {
    Id(i32),
    Name(String),
    #[default]
    Null,
}

fn default_scale() -> f64 {
    1.0
}

#[derive(Debug, Deserialize)]
struct HyprMonitor {
    #[serde(default)]
    id: i32,
    #[serde(default)]
    name: String,
    #[serde(default)]
    x: i32,
    #[serde(default)]
    y: i32,
    #[serde(default)]
    width: i32,
    #[serde(default)]
    height: i32,
    #[serde(default = "default_scale")]
    scale: f64,
    #[serde(default)]
    transform: u32,
    #[serde(default, rename = "activeWorkspace")]
    active_workspace: HyprWorkspaceRef,
    #[serde(default)]
    focused: bool,
}

#[derive(Debug, Default, Deserialize)]
struct HyprActiveWindow {
    #[serde(default)]
    address: String,
}

#[derive(Debug, Deserialize)]
struct HyprClient {
    #[serde(default)]
    address: String,
    #[serde(default)]
    class: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    at: [i32; 2],
    #[serde(default)]
    size: [i32; 2],
    #[serde(default)]
    workspace: HyprWorkspaceRef,
    #[serde(default)]
    monitor: HyprMonitorRef,
    #[serde(default)]
    mapped: bool,
    #[serde(default)]
    hidden: bool,
    #[serde(default)]
    floating: bool,
    #[serde(default, deserialize_with = "deserialize_bool_or_int")]
    fullscreen: bool,
}

fn deserialize_bool_or_int<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: Deserializer<'de>,
{
    struct BoolOrIntVisitor;

    impl<'de> Visitor<'de> for BoolOrIntVisitor {
        type Value = bool;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("a boolean or integer")
        }

        fn visit_bool<E: de::Error>(self, v: bool) -> Result<bool, E> {
            Ok(v)
        }

        fn visit_i64<E: de::Error>(self, v: i64) -> Result<bool, E> {
            Ok(v != 0)
        }

        fn visit_u64<E: de::Error>(self, v: u64) -> Result<bool, E> {
            Ok(v != 0)
        }

        fn visit_unit<E: de::Error>(self) -> Result<bool, E> {
            Ok(false)
        }

        fn visit_none<E: de::Error>(self) -> Result<bool, E> {
            Ok(false)
        }
    }

    deserializer.deserialize_any(BoolOrIntVisitor)
}

/// Parses raw JSON responses from `j/clients`, `j/activewindow`, and `j/monitors`
/// into a [`WmSnapshot`].
pub fn parse_snapshot_json(
    clients_json: &str,
    active_json: &str,
    monitors_json: &str,
) -> Result<WmSnapshot, WmError> {
    let raw_monitors: Vec<HyprMonitor> = serde_json::from_str(monitors_json)?;
    let raw_active: HyprActiveWindow = serde_json::from_str(active_json)?;
    let raw_clients: Vec<HyprClient> = serde_json::from_str(clients_json)?;

    let monitors: Vec<MonitorInfo> = raw_monitors
        .into_iter()
        .map(|m| MonitorInfo {
            id: m.id,
            name: m.name,
            x: m.x,
            y: m.y,
            width: m.width,
            height: m.height,
            scale: m.scale,
            transform: m.transform,
            active_workspace_id: m.active_workspace.id,
            focused: m.focused,
        })
        .collect();

    let active_window_id = Some(raw_active.address)
        .map(|a| a.trim().to_string())
        .filter(|a| !a.is_empty());

    let windows: Vec<WindowInfo> = raw_clients
        .into_iter()
        .map(|c| {
            let monitor = match c.monitor {
                HyprMonitorRef::Id(id) => monitors
                    .iter()
                    .find(|m| m.id == id)
                    .map(|m| m.name.clone())
                    .unwrap_or_else(|| id.to_string()),
                HyprMonitorRef::Name(name) => name,
                HyprMonitorRef::Null => String::new(),
            };

            let active = active_window_id
                .as_deref()
                .is_some_and(|aid| window_ids_match(&c.address, aid));

            WindowInfo {
                id: c.address,
                class_name: c.class,
                title: c.title,
                icon: String::new(),
                x: c.at[0],
                y: c.at[1],
                w: c.size[0],
                h: c.size[1],
                monitor,
                workspace_id: c.workspace.id,
                mapped: c.mapped,
                hidden: c.hidden,
                floating: c.floating,
                fullscreen: c.fullscreen,
                active,
            }
        })
        .collect();

    let focused_mon = monitors.iter().find(|m| m.focused);
    let active_monitor = focused_mon.map(|m| m.name.clone());
    let active_workspace_id = focused_mon.map(|m| m.active_workspace_id);

    Ok(WmSnapshot {
        windows,
        monitors,
        active_window_id,
        active_workspace_id,
        active_monitor,
    })
}

// ── Socket2 line parsing & persistent buffer ────────────────────────────────

/// Parses a single Hyprland Socket2 event line into a [`WmEvent`], if relevant.
pub fn parse_socket2_line(line: &str) -> Option<WmEvent> {
    let trimmed = line.trim_end_matches(['\r', '\n']);
    if trimmed.is_empty() {
        return None;
    }

    let Some((event, data)) = trimmed.split_once(">>") else {
        return match trimmed {
            "configreloaded" => Some(WmEvent::NeedsResync),
            _ => None,
        };
    };

    match event {
        "activewindowv2" => Some(WmEvent::ActiveWindowChanged {
            id: data.to_string(),
        }),
        "openwindow" | "fullscreen" | "configreloaded" => Some(WmEvent::NeedsResync),
        "closewindow" => Some(WmEvent::WindowClosed {
            id: data.to_string(),
        }),
        "movewindowv2" => {
            let mut parts = data.splitn(3, ',');
            let id = parts.next()?.trim();
            let ws_str = parts.next()?.trim();
            if id.is_empty() {
                return None;
            }
            let workspace_id = ws_str.parse::<i32>().ok()?;
            Some(WmEvent::WindowMovedWorkspace {
                id: id.to_string(),
                workspace_id,
            })
        }
        "workspacev2" => {
            let ws_str = data.split(',').next()?.trim();
            let workspace_id = ws_str.parse::<i32>().ok()?;
            Some(WmEvent::WorkspaceChanged { workspace_id })
        }
        "changefloatingmode" => {
            let mut parts = data.splitn(2, ',');
            let id = parts.next()?.trim();
            let mode = parts.next()?.trim();
            if id.is_empty() {
                return None;
            }
            let floating = match mode {
                "1" | "true" => true,
                "0" | "false" => false,
                _ => return None,
            };
            Some(WmEvent::WindowFloatingChanged {
                id: id.to_string(),
                floating,
            })
        }
        "focusedmon" | "focusedmonv2" => {
            let mut parts = data.splitn(2, ',');
            let monitor = parts.next()?.trim();
            if monitor.is_empty() {
                return None;
            }
            let workspace_id = parts
                .next()
                .map(str::trim)
                .and_then(|ws| ws.parse::<i32>().ok());
            Some(WmEvent::FocusedMonitorChanged {
                monitor: monitor.to_string(),
                workspace_id,
            })
        }
        "windowtitlev2" => {
            let mut parts = data.splitn(2, ',');
            let id = parts.next()?.trim();
            if id.is_empty() {
                return None;
            }
            let title = parts.next().unwrap_or_default().to_string();
            Some(WmEvent::WindowTitleChanged {
                id: id.to_string(),
                title,
            })
        }
        _ => None,
    }
}

/// Persistent line-oriented buffer for non-blocking Socket2 reads.
#[derive(Debug, Default)]
pub struct EventBuffer {
    buf: Vec<u8>,
}

impl EventBuffer {
    /// Creates an empty [`EventBuffer`].
    pub fn new() -> Self {
        Self {
            buf: Vec::with_capacity(4096),
        }
    }

    /// Clears all buffered bytes.
    pub fn clear(&mut self) {
        self.buf.clear();
    }

    /// Appends raw bytes, protecting against unbounded growth above 64 KiB.
    pub fn push_bytes(&mut self, bytes: &[u8]) {
        if self.buf.len().saturating_add(bytes.len()) > MAX_EVENT_BUFFER_BYTES {
            tracing::warn!(
                buffered = self.buf.len(),
                incoming = bytes.len(),
                "Socket2 event buffer exceeded {} bytes; discarding buffered data",
                MAX_EVENT_BUFFER_BYTES
            );
            self.buf.clear();
            if bytes.len() <= MAX_EVENT_BUFFER_BYTES {
                self.buf.extend_from_slice(bytes);
            }
            return;
        }
        self.buf.extend_from_slice(bytes);
    }

    /// Extracts all complete newline-delimited events, keeping any trailing partial line.
    pub fn drain_events(&mut self) -> Vec<WmEvent> {
        let mut events = Vec::new();
        let mut start = 0;

        while let Some(rel_nl) = self.buf[start..].iter().position(|&b| b == b'\n') {
            let nl_idx = start + rel_nl;
            let line = String::from_utf8_lossy(&self.buf[start..nl_idx]);
            if let Some(ev) = parse_socket2_line(&line) {
                events.push(ev);
            }
            start = nl_idx + 1;
        }

        if start > 0 {
            self.buf.drain(..start);
        }

        events
    }
}

// ── HyprlandBackend ─────────────────────────────────────────────────────────

/// Hyprland window manager backend backed by Socket1 (queries/dispatch) and
/// non-blocking Socket2 (event stream).
#[derive(Debug)]
pub struct HyprlandBackend {
    socket1_path: PathBuf,
    socket2_path: PathBuf,
    syntax: DispatchSyntax,
    event_stream: Option<UnixStream>,
    event_buffer: EventBuffer,
}

impl HyprlandBackend {
    /// Connects to the active Hyprland instance using `XDG_RUNTIME_DIR` and
    /// `HYPRLAND_INSTANCE_SIGNATURE`.
    pub fn connect() -> Result<Self, WmError> {
        let (socket1, socket2) = resolve_socket_paths(
            std::env::var_os("XDG_RUNTIME_DIR").as_deref(),
            std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").as_deref(),
        )?;
        Self::connect_with_paths(socket1, socket2)
    }

    /// Connects to Hyprland using explicit Socket1 and Socket2 paths.
    pub fn connect_with_paths(socket1: PathBuf, socket2: PathBuf) -> Result<Self, WmError> {
        let event_stream = UnixStream::connect(&socket2)?;
        event_stream.set_nonblocking(true)?;

        let syntax = detect_dispatch_syntax(&socket1);
        tracing::info!(
            socket1 = %socket1.display(),
            socket2 = %socket2.display(),
            ?syntax,
            "Connected to Hyprland IPC"
        );

        Ok(Self {
            socket1_path: socket1,
            socket2_path: socket2,
            syntax,
            event_stream: Some(event_stream),
            event_buffer: EventBuffer::new(),
        })
    }

    /// Returns the detected dispatch syntax (`Legacy` or `Lua`).
    pub fn dispatch_syntax(&self) -> DispatchSyntax {
        self.syntax
    }

    fn ipc_request(&self, cmd: &str) -> Result<String, WmError> {
        ipc_request_at(&self.socket1_path, cmd)
    }

    fn execute_steps(&self, steps: &[DispatchStep]) -> Result<(), WmError> {
        for step in steps {
            tracing::debug!(cmd = %step.cmd, "Hyprland dispatch");
            let resp = self.ipc_request(&step.cmd)?;
            tracing::debug!(response = %resp.trim(), "Hyprland dispatch response");
            if step.sleep_after_ms > 0 {
                thread::sleep(Duration::from_millis(step.sleep_after_ms));
            }
        }
        Ok(())
    }
}

fn ipc_request_at(socket1_path: &PathBuf, cmd: &str) -> Result<String, WmError> {
    let mut stream = UnixStream::connect(socket1_path)?;
    stream.set_read_timeout(Some(SOCKET_IO_TIMEOUT))?;
    stream.set_write_timeout(Some(SOCKET_IO_TIMEOUT))?;
    stream.write_all(cmd.as_bytes())?;

    let mut resp = String::new();
    stream.read_to_string(&mut resp)?;
    Ok(resp)
}

fn detect_dispatch_syntax(socket1_path: &PathBuf) -> DispatchSyntax {
    let version_resp = match ipc_request_at(socket1_path, "version") {
        Ok(resp) => resp,
        Err(err) => {
            tracing::warn!(error = %err, "Failed to query Hyprland version; defaulting to Legacy dispatch syntax");
            return DispatchSyntax::Legacy;
        }
    };

    let Some((major, minor)) = parse_hyprland_version(&version_resp) else {
        return DispatchSyntax::Legacy;
    };
    if major == 0 && minor < 55 {
        return DispatchSyntax::Legacy;
    }

    // Query lightweight `status` (~3ms) first; only fall back to `systeminfo`
    // (~1.8s hardware probe) if `status` fails or omits `configProvider:`.
    let provider_resp = match ipc_request_at(socket1_path, "status") {
        Ok(resp) if resp.to_ascii_lowercase().contains("configprovider:") => Some(resp),
        Ok(_) => {
            tracing::debug!("Hyprland status omitted configProvider; falling back to systeminfo");
            match ipc_request_at(socket1_path, "systeminfo") {
                Ok(resp) => Some(resp),
                Err(err) => {
                    tracing::warn!(error = %err, "Failed to query Hyprland systeminfo; defaulting to Legacy dispatch syntax");
                    None
                }
            }
        }
        Err(err) => {
            tracing::debug!(error = %err, "Failed to query Hyprland status; falling back to systeminfo");
            match ipc_request_at(socket1_path, "systeminfo") {
                Ok(resp) => Some(resp),
                Err(err) => {
                    tracing::warn!(error = %err, "Failed to query Hyprland systeminfo; defaulting to Legacy dispatch syntax");
                    None
                }
            }
        }
    };

    detect_dispatch_syntax_from_responses(&version_resp, provider_resp.as_deref())
}

impl WmBackend for HyprlandBackend {
    fn name(&self) -> &'static str {
        "hyprland"
    }

    fn capabilities(&self) -> WmCapabilities {
        WmCapabilities::full()
    }

    fn snapshot(&mut self) -> Result<WmSnapshot, WmError> {
        let clients_json = self.ipc_request("j/clients")?;
        let active_json = self.ipc_request("j/activewindow")?;
        let monitors_json = self.ipc_request("j/monitors")?;
        parse_snapshot_json(&clients_json, &active_json, &monitors_json)
    }

    fn event_fd(&self) -> Option<RawFd> {
        self.event_stream.as_ref().map(|s| s.as_raw_fd())
    }

    fn read_events(&mut self) -> Result<Vec<WmEvent>, WmError> {
        let Some(stream) = self.event_stream.as_mut() else {
            return Err(WmError::NotConnected);
        };

        let mut buf = [0u8; 4096];
        let mut disconnected = false;
        let mut fatal_err: Option<io::Error> = None;

        loop {
            match stream.read(&mut buf) {
                Ok(0) => {
                    tracing::warn!("Hyprland Socket2 reached EOF");
                    disconnected = true;
                    break;
                }
                Ok(n) => {
                    self.event_buffer.push_bytes(&buf[..n]);
                }
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                    break;
                }
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {
                    continue;
                }
                Err(err)
                    if matches!(
                        err.kind(),
                        io::ErrorKind::BrokenPipe
                            | io::ErrorKind::ConnectionReset
                            | io::ErrorKind::ConnectionAborted
                            | io::ErrorKind::NotConnected
                    ) =>
                {
                    tracing::warn!(error = %err, "Hyprland Socket2 disconnected");
                    disconnected = true;
                    break;
                }
                Err(err) => {
                    tracing::error!(error = %err, "Hyprland Socket2 read error");
                    disconnected = true;
                    fatal_err = Some(err);
                    break;
                }
            }
        }

        let events = self.event_buffer.drain_events();

        if disconnected {
            self.event_stream = None;
            if !events.is_empty() {
                return Ok(events);
            }
            if let Some(err) = fatal_err {
                return Err(WmError::Io(err));
            }
            return Err(WmError::NotConnected);
        }

        Ok(events)
    }

    fn reconnect_events(&mut self) -> Result<(), WmError> {
        self.event_stream = None;
        self.event_buffer.clear();
        let stream = UnixStream::connect(&self.socket2_path)?;
        stream.set_nonblocking(true)?;
        self.event_stream = Some(stream);
        tracing::info!(socket2 = %self.socket2_path.display(), "Reconnected to Hyprland Socket2");
        Ok(())
    }

    fn dispatch(&mut self, action: WindowAction) -> Result<(), WmError> {
        match action {
            WindowAction::LaunchClass { class_name } => launcher::launch_class(&class_name),
            WindowAction::LaunchCmd { cmd } => launcher::launch_cmd(&cmd),
            WindowAction::CloseAll { class_name } => {
                let clients_json = self.ipc_request("j/clients")?;
                let clients: Vec<HyprClient> = serde_json::from_str(&clients_json)?;
                for client in clients {
                    if client.class.eq_ignore_ascii_case(&class_name)
                        && !client.address.trim().is_empty()
                    {
                        let steps = format_dispatch_steps(
                            self.syntax,
                            &WindowAction::Close { id: client.address },
                        );
                        self.execute_steps(&steps)?;
                    }
                }
                Ok(())
            }
            other => {
                let steps = format_dispatch_steps(self.syntax, &other);
                self.execute_steps(&steps)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::net::UnixListener;
    use std::path::Path;
    use std::sync::{Arc, Mutex};

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new_in(base: &Path, name: &str) -> Self {
            let path = base.join(name);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn temp(prefix: &str) -> Self {
            static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "snappy_wm_hypr_{prefix}_{}_{n}",
                std::process::id()
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn socket_path_resolution_and_fallbacks() {
        // Missing / empty HIS
        assert!(matches!(
            resolve_socket_paths(Some(OsStr::new("/run/user/1000")), None),
            Err(WmError::EnvMissing("HYPRLAND_INSTANCE_SIGNATURE"))
        ));
        assert!(matches!(
            resolve_socket_paths(Some(OsStr::new("/run/user/1000")), Some(OsStr::new(""))),
            Err(WmError::EnvMissing("HYPRLAND_INSTANCE_SIGNATURE"))
        ));

        // XDG_RUNTIME_DIR match
        let tmp = TempDirGuard::temp("sock");
        let his = "test_his_xrd";
        let xrd_hypr = tmp.path().join("hypr").join(his);
        fs::create_dir_all(&xrd_hypr).unwrap();
        let xrd_s1 = xrd_hypr.join(".socket.sock");
        fs::write(&xrd_s1, b"").unwrap();

        let (s1, s2) = resolve_socket_paths(Some(tmp.path().as_os_str()), Some(OsStr::new(his))).unwrap();
        assert_eq!(s1, xrd_s1);
        assert_eq!(s2, xrd_hypr.join(".socket2.sock"));

        // Fallback to /tmp/hypr/$HIS when XDG_RUNTIME_DIR lacks socket
        let unique_his = format!("snappy_wm_fallback_test_{}", std::process::id());
        let tmp_hypr_base = PathBuf::from("/tmp/hypr");
        let fallback_guard = TempDirGuard::new_in(&tmp_hypr_base, &unique_his);
        let fb_s1 = fallback_guard.path().join(".socket.sock");
        fs::write(&fb_s1, b"").unwrap();

        let (s1, s2) = resolve_socket_paths(
            Some(tmp.path().as_os_str()),
            Some(OsStr::new(&unique_his)),
        )
        .unwrap();
        assert_eq!(s1, fb_s1);
        assert_eq!(s2, fallback_guard.path().join(".socket2.sock"));

        // Neither exists -> NotFound
        let err = resolve_socket_paths(
            Some(tmp.path().as_os_str()),
            Some(OsStr::new("definitely_nonexistent_his_12345")),
        )
        .unwrap_err();
        assert!(matches!(err, WmError::Io(ref e) if e.kind() == io::ErrorKind::NotFound));
    }

    #[test]
    fn version_parsing_and_syntax_detection() {
        assert_eq!(parse_hyprland_version("Hyprland 0.57.2 (v0.57.2)"), Some((0, 57)));
        assert_eq!(parse_hyprland_version("version: v0.55.0-rc1"), Some((0, 55)));
        assert_eq!(parse_hyprland_version("Tag: v1.0.0\n"), Some((1, 0)));
        assert_eq!(parse_hyprland_version("no version here v.2 v1."), None);

        assert_eq!(
            detect_dispatch_syntax_from_responses(
                "Hyprland v0.54.3",
                Some("configProvider: lua")
            ),
            DispatchSyntax::Legacy
        );
        assert_eq!(
            detect_dispatch_syntax_from_responses(
                "Hyprland v0.57.2",
                Some("configProvider: legacy")
            ),
            DispatchSyntax::Legacy
        );
        assert_eq!(
            detect_dispatch_syntax_from_responses("Hyprland v0.57.2", None),
            DispatchSyntax::Legacy
        );
        assert_eq!(
            detect_dispatch_syntax_from_responses(
                "Hyprland v0.55.0",
                Some("something\nconfigProvider: lua\n")
            ),
            DispatchSyntax::Lua
        );
        assert_eq!(
            detect_dispatch_syntax_from_responses(
                "Hyprland v1.0.0",
                Some("configProvider: lua")
            ),
            DispatchSyntax::Lua
        );
    }

    #[test]
    fn dispatch_step_formatting_legacy_and_lua() {
        let focus = WindowAction::Focus {
            id: "0xabc".to_string(),
        };
        assert_eq!(
            format_dispatch_steps(DispatchSyntax::Legacy, &focus),
            vec![
                DispatchStep {
                    cmd: "dispatch focuswindow address:0xabc".to_string(),
                    sleep_after_ms: 5,
                },
                DispatchStep {
                    cmd: "dispatch alterzorder top".to_string(),
                    sleep_after_ms: 0,
                },
            ]
        );
        assert_eq!(
            format_dispatch_steps(DispatchSyntax::Lua, &focus),
            vec![
                DispatchStep {
                    cmd: "dispatch hl.dsp.focus({ window = \"address:0xabc\" })".to_string(),
                    sleep_after_ms: 0,
                },
                DispatchStep {
                    cmd: "dispatch hl.dsp.window.alter_zorder({ mode = \"top\", window = \"address:0xabc\" })".to_string(),
                    sleep_after_ms: 0,
                },
                DispatchStep {
                    cmd: "dispatch hl.dsp.focus({ window = \"activewindow\" })".to_string(),
                    sleep_after_ms: 0,
                },
            ]
        );

        let fs_action = WindowAction::ToggleFullscreen {
            id: "0x123".to_string(),
        };
        assert_eq!(
            format_dispatch_steps(DispatchSyntax::Legacy, &fs_action),
            vec![
                DispatchStep {
                    cmd: "dispatch focuswindow address:0x123".to_string(),
                    sleep_after_ms: 5,
                },
                DispatchStep {
                    cmd: "dispatch alterzorder top".to_string(),
                    sleep_after_ms: 5,
                },
                DispatchStep {
                    cmd: "dispatch fullscreen".to_string(),
                    sleep_after_ms: 0,
                },
            ]
        );
        assert_eq!(
            format_dispatch_steps(DispatchSyntax::Lua, &fs_action),
            vec![DispatchStep {
                cmd: "dispatch hl.dsp.window.fullscreen({ window = \"address:0x123\", action = \"toggle\" })".to_string(),
                sleep_after_ms: 0,
            }]
        );

        let mv = WindowAction::MoveToWorkspace {
            id: "0x9".to_string(),
            workspace_id: 4,
        };
        assert_eq!(
            format_dispatch_steps(DispatchSyntax::Legacy, &mv)[0].cmd,
            "dispatch movetoworkspace 4,address:0x9"
        );
        assert_eq!(
            format_dispatch_steps(DispatchSyntax::Lua, &mv)[0].cmd,
            "dispatch hl.dsp.window.move({ workspace = \"4\", window = \"address:0x9\" })"
        );

        let close = WindowAction::Close {
            id: "0x1".to_string(),
        };
        assert_eq!(
            format_dispatch_steps(DispatchSyntax::Legacy, &close)[0].cmd,
            "dispatch closewindow address:0x1"
        );
        assert_eq!(
            format_dispatch_steps(DispatchSyntax::Lua, &close)[0].cmd,
            "dispatch hl.dsp.window.close({ window = \"address:0x1\" })"
        );

        let float = WindowAction::ToggleFloat {
            id: "0x2".to_string(),
        };
        assert_eq!(
            format_dispatch_steps(DispatchSyntax::Legacy, &float)[0].cmd,
            "dispatch togglefloating address:0x2"
        );
        assert_eq!(
            format_dispatch_steps(DispatchSyntax::Lua, &float)[0].cmd,
            "dispatch hl.dsp.window.float({ window = \"address:0x2\", action = \"toggle\" })"
        );

        let launch_cmd = WindowAction::LaunchCmd {
            cmd: "kitty --single-instance".to_string(),
        };
        assert_eq!(
            format_dispatch_steps(DispatchSyntax::Legacy, &launch_cmd)[0].cmd,
            "dispatch exec [silent] kitty --single-instance"
        );
        assert_eq!(
            format_dispatch_steps(DispatchSyntax::Lua, &launch_cmd)[0].cmd,
            "dispatch exec [silent] kitty --single-instance"
        );
    }

    #[test]
    fn parse_snapshot_v057_quirks_and_fields() {
        let monitors_json = r#"[
            {
                "id": 0,
                "name": "DP-1",
                "x": 0,
                "y": 0,
                "width": 2560,
                "height": 1440,
                "scale": 1.25,
                "activeWorkspace": { "id": 2, "name": "2" },
                "focused": true
            },
            {
                "id": 1,
                "name": "HDMI-A-1",
                "x": 2560,
                "y": 0,
                "width": 1920,
                "height": 1080,
                "scale": 1.0,
                "transform": 1,
                "activeWorkspace": { "id": 5, "name": "5" },
                "focused": false
            }
        ]"#;

        let clients_json = r#"[
            {
                "address": "0x55a1",
                "mapped": true,
                "hidden": false,
                "at": [100, 200],
                "size": [1200, 800],
                "workspace": { "id": 2, "name": "2" },
                "floating": false,
                "monitor": 0,
                "class": "kitty",
                "title": "Shell",
                "fullscreen": 2
            },
            {
                "address": "0x55b2",
                "mapped": true,
                "hidden": true,
                "at": [2600, 40],
                "size": [900, 700],
                "workspace": { "id": 5, "name": "5" },
                "floating": true,
                "monitor": 99,
                "class": "firefox",
                "title": "Docs",
                "fullscreen": 0
            },
            {
                "address": "0x55c3",
                "mapped": true,
                "hidden": false,
                "at": [10, 20],
                "size": [400, 300],
                "workspace": { "id": 1, "name": "1" },
                "floating": true,
                "monitor": "HDMI-A-1",
                "class": "pavucontrol",
                "title": "Volume",
                "fullscreen": true
            }
        ]"#;

        let active_json = r#"{ "address": "0x55A1" }"#;

        let snap = parse_snapshot_json(clients_json, active_json, monitors_json).unwrap();
        assert_eq!(snap.monitors.len(), 2);
        assert_eq!(snap.monitors[0].transform, 0);
        assert_eq!(
            snap.monitors[0].logical_rect(),
            snappy_core::state::Rect::new(0, 0, 2048, 1152)
        );
        assert_eq!(snap.monitors[1].transform, 1);
        assert_eq!(
            snap.monitors[1].logical_rect(),
            snappy_core::state::Rect::new(2560, 0, 1080, 1920)
        );
        assert_eq!(snap.active_monitor.as_deref(), Some("DP-1"));
        assert_eq!(snap.active_workspace_id, Some(2));
        assert_eq!(snap.active_window_id.as_deref(), Some("0x55A1"));

        assert_eq!(snap.windows.len(), 3);

        let w0 = &snap.windows[0];
        assert_eq!(w0.id, "0x55a1");
        assert_eq!(w0.class_name, "kitty");
        assert_eq!(w0.title, "Shell");
        assert_eq!(w0.icon, "");
        assert_eq!((w0.x, w0.y, w0.w, w0.h), (100, 200, 1200, 800));
        assert_eq!(w0.monitor, "DP-1");
        assert_eq!(w0.workspace_id, 2);
        assert!(w0.mapped);
        assert!(!w0.hidden);
        assert!(!w0.floating);
        assert!(w0.fullscreen);
        assert!(w0.active);

        let w1 = &snap.windows[1];
        assert_eq!(w1.monitor, "99");
        assert!(!w1.fullscreen);
        assert!(!w1.active);
        assert!(w1.floating);
        assert!(w1.hidden);

        let w2 = &snap.windows[2];
        assert_eq!(w2.monitor, "HDMI-A-1");
        assert!(w2.fullscreen);

        // Empty activewindow `{}`
        let empty_active_snap = parse_snapshot_json(clients_json, "{}", monitors_json).unwrap();
        assert_eq!(empty_active_snap.active_window_id, None);
        assert!(empty_active_snap.windows.iter().all(|w| !w.active));
    }

    #[test]
    fn socket2_line_parsing_and_event_buffer_edge_cases() {
        assert_eq!(
            parse_socket2_line("activewindowv2>>55a1\r"),
            Some(WmEvent::ActiveWindowChanged {
                id: "55a1".to_string()
            })
        );
        assert_eq!(
            parse_socket2_line("openwindow>>55a1,1,kitty,term"),
            Some(WmEvent::NeedsResync)
        );
        assert_eq!(
            parse_socket2_line("closewindow>>55a1"),
            Some(WmEvent::WindowClosed {
                id: "55a1".to_string()
            })
        );
        assert_eq!(
            parse_socket2_line("movewindowv2>>55a1,3,three"),
            Some(WmEvent::WindowMovedWorkspace {
                id: "55a1".to_string(),
                workspace_id: 3
            })
        );
        assert_eq!(
            parse_socket2_line("workspacev2>>4,four"),
            Some(WmEvent::WorkspaceChanged { workspace_id: 4 })
        );
        assert_eq!(
            parse_socket2_line("changefloatingmode>>55a1,1"),
            Some(WmEvent::WindowFloatingChanged {
                id: "55a1".to_string(),
                floating: true
            })
        );
        assert_eq!(
            parse_socket2_line("fullscreen>>1"),
            Some(WmEvent::NeedsResync)
        );
        assert_eq!(
            parse_socket2_line("focusedmon>>DP-1,2"),
            Some(WmEvent::FocusedMonitorChanged {
                monitor: "DP-1".to_string(),
                workspace_id: Some(2)
            })
        );
        assert_eq!(
            parse_socket2_line("focusedmon>>DP-1,special"),
            Some(WmEvent::FocusedMonitorChanged {
                monitor: "DP-1".to_string(),
                workspace_id: None
            })
        );
        assert_eq!(
            parse_socket2_line("changefloatingmode>>55a1,0"),
            Some(WmEvent::WindowFloatingChanged {
                id: "55a1".to_string(),
                floating: false
            })
        );
        assert_eq!(
            parse_socket2_line("focusedmonv2>>HDMI-A-1,7"),
            Some(WmEvent::FocusedMonitorChanged {
                monitor: "HDMI-A-1".to_string(),
                workspace_id: Some(7)
            })
        );
        assert_eq!(
            parse_socket2_line("windowtitlev2>>55a1,Docs, Part 2"),
            Some(WmEvent::WindowTitleChanged {
                id: "55a1".to_string(),
                title: "Docs, Part 2".to_string(),
            })
        );
        assert_eq!(
            parse_socket2_line("configreloaded"),
            Some(WmEvent::NeedsResync)
        );
        assert_eq!(
            parse_socket2_line("configreloaded>>"),
            Some(WmEvent::NeedsResync)
        );
        assert_eq!(parse_socket2_line("unknown>>foo"), None);
        assert_eq!(parse_socket2_line(""), None);

        // Partial + batched multi-line + CRLF buffering
        let mut buf = EventBuffer::new();
        buf.push_bytes(b"activewindowv2>>0x11\r\nmovewindow");
        assert_eq!(
            buf.drain_events(),
            vec![WmEvent::ActiveWindowChanged {
                id: "0x11".to_string()
            }]
        );
        buf.push_bytes(b"v2>>0x11,2,ws2\nclosewindow>>0x11\n");
        assert_eq!(
            buf.drain_events(),
            vec![
                WmEvent::WindowMovedWorkspace {
                    id: "0x11".to_string(),
                    workspace_id: 2
                },
                WmEvent::WindowClosed {
                    id: "0x11".to_string()
                },
            ]
        );

        // Overflow protection (> 64 KiB) discards stale partial buffer cleanly
        let huge = vec![b'a'; MAX_EVENT_BUFFER_BYTES + 10];
        buf.push_bytes(b"partial");
        buf.push_bytes(&huge);
        assert!(buf.drain_events().is_empty());
        buf.push_bytes(b"closewindow>>0x99\n");
        assert_eq!(
            buf.drain_events(),
            vec![WmEvent::WindowClosed {
                id: "0x99".to_string()
            }]
        );
    }

    #[test]
    fn mock_hyprland_sockets_end_to_end() {
        let tmp = TempDirGuard::temp("mock_ipc");
        let s1_path = tmp.path().join(".socket.sock");
        let s2_path = tmp.path().join(".socket2.sock");

        let s1_listener = UnixListener::bind(&s1_path).unwrap();
        let s2_listener = UnixListener::bind(&s2_path).unwrap();

        let recorded_cmds: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let recorded_clone = Arc::clone(&recorded_cmds);

        let s1_thread = thread::spawn(move || {
            for stream in s1_listener.incoming() {
                let Ok(mut stream) = stream else { break };
                stream
                    .set_read_timeout(Some(Duration::from_millis(200)))
                    .unwrap();
                let mut buf = [0u8; 1024];
                let n = stream.read(&mut buf).unwrap_or(0);
                let cmd = String::from_utf8_lossy(&buf[..n]).to_string();
                recorded_clone.lock().unwrap().push(cmd.clone());

                let reply = match cmd.as_str() {
                    "version" => "Hyprland v0.57.2",
                    "status" => "configProvider: lua\nbackend: drm\n",
                    "systeminfo" => "configProvider: lua\n",
                    "j/clients" => {
                        r#"[{"address":"0x1","class":"kitty","title":"t","at":[0,0],"size":[100,100],"workspace":{"id":1},"monitor":0,"mapped":true,"hidden":false,"floating":false,"fullscreen":0},{"address":"0x2","class":"Kitty","title":"t2","at":[10,10],"size":[100,100],"workspace":{"id":1},"monitor":0,"mapped":true,"hidden":false,"floating":false,"fullscreen":0}]"#
                    }
                    "j/activewindow" => r#"{"address":"0x1"}"#,
                    "j/monitors" => {
                        r#"[{"id":0,"name":"DP-1","x":0,"y":0,"width":1920,"height":1080,"scale":1.0,"activeWorkspace":{"id":1},"focused":true}]"#
                    }
                    "QUIT_MOCK" => break,
                    _ => "ok",
                };
                let _ = stream.write_all(reply.as_bytes());
            }
        });

        let s2_thread = thread::spawn(move || {
            let (mut conn, _) = s2_listener.accept().unwrap();
            conn.write_all(b"workspacev2>>2,two\nactivewindowv2>>0x2\n")
                .unwrap();
            // Keep connection open briefly then drop to trigger EOF
            thread::sleep(Duration::from_millis(100));
            drop(conn);

            // Accept reconnect
            if let Ok((mut conn2, _)) = s2_listener.accept() {
                let _ = conn2.write_all(b"closewindow>>0x2\n");
            }
        });

        let mut backend = HyprlandBackend::connect_with_paths(s1_path.clone(), s2_path).unwrap();
        assert_eq!(backend.name(), "hyprland");
        assert_eq!(backend.dispatch_syntax(), DispatchSyntax::Lua);
        assert!(backend.event_fd().is_some());
        {
            let cmds = recorded_cmds.lock().unwrap();
            assert!(cmds.iter().any(|c| c == "status"));
            assert!(!cmds.iter().any(|c| c == "systeminfo"));
        }

        let snap = backend.snapshot().unwrap();
        assert_eq!(snap.windows.len(), 2);

        // CloseAll should close both kitty windows with Lua syntax
        backend
            .dispatch(WindowAction::CloseAll {
                class_name: "kitty".to_string(),
            })
            .unwrap();
        {
            let cmds = recorded_cmds.lock().unwrap();
            assert!(cmds.iter().any(|c| c == "dispatch hl.dsp.window.close({ window = \"address:0x1\" })"));
            assert!(cmds.iter().any(|c| c == "dispatch hl.dsp.window.close({ window = \"address:0x2\" })"));
        }

        // Wait briefly for initial socket2 write + EOF
        thread::sleep(Duration::from_millis(160));
        let events = backend.read_events().unwrap();
        assert_eq!(
            events,
            vec![
                WmEvent::WorkspaceChanged { workspace_id: 2 },
                WmEvent::ActiveWindowChanged {
                    id: "0x2".to_string()
                },
            ]
        );
        // Stream was dropped on EOF after returning parsed events; next read returns NotConnected
        assert!(matches!(backend.read_events(), Err(WmError::NotConnected)));
        assert!(backend.event_fd().is_none());

        backend.reconnect_events().unwrap();
        assert!(backend.event_fd().is_some());
        thread::sleep(Duration::from_millis(50));
        let events2 = backend.read_events().unwrap();
        assert_eq!(
            events2,
            vec![WmEvent::WindowClosed {
                id: "0x2".to_string()
            }]
        );

        let _ = ipc_request_at(&s1_path, "QUIT_MOCK");
        let _ = s1_thread.join();
        let _ = s2_thread.join();
    }

    #[test]
    fn mock_hyprland_status_falls_back_to_systeminfo() {
        let tmp = TempDirGuard::temp("mock_ipc_fallback");
        let s1_path = tmp.path().join(".socket.sock");
        let s2_path = tmp.path().join(".socket2.sock");

        let s1_listener = UnixListener::bind(&s1_path).unwrap();
        let s2_listener = UnixListener::bind(&s2_path).unwrap();

        let recorded_cmds: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let recorded_clone = Arc::clone(&recorded_cmds);

        let s1_thread = thread::spawn(move || {
            for stream in s1_listener.incoming() {
                let Ok(mut stream) = stream else { break };
                stream
                    .set_read_timeout(Some(Duration::from_millis(200)))
                    .unwrap();
                let mut buf = [0u8; 1024];
                let n = stream.read(&mut buf).unwrap_or(0);
                let cmd = String::from_utf8_lossy(&buf[..n]).to_string();
                recorded_clone.lock().unwrap().push(cmd.clone());

                let reply = match cmd.as_str() {
                    "version" => "Hyprland v0.57.2",
                    "status" => "unknown request",
                    "systeminfo" => "configProvider: lua\n",
                    "QUIT_MOCK" => break,
                    _ => "ok",
                };
                let _ = stream.write_all(reply.as_bytes());
            }
        });

        let s2_thread = thread::spawn(move || {
            let _conn = s2_listener.accept();
            thread::sleep(Duration::from_millis(50));
        });

        let backend = HyprlandBackend::connect_with_paths(s1_path.clone(), s2_path).unwrap();
        assert_eq!(backend.dispatch_syntax(), DispatchSyntax::Lua);
        {
            let cmds = recorded_cmds.lock().unwrap();
            assert!(cmds.iter().any(|c| c == "status"));
            assert!(cmds.iter().any(|c| c == "systeminfo"));
        }

        let _ = ipc_request_at(&s1_path, "QUIT_MOCK");
        let _ = s1_thread.join();
        let _ = s2_thread.join();
    }
}
