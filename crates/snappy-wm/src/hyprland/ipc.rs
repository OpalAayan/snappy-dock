//! Hyprland Socket1 IPC client, version/syntax detection, and dispatch step formatting.

use std::ffi::OsStr;
use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use snappy_core::wm_types::WindowAction;

use crate::WmError;

const SOCKET_IO_TIMEOUT: Duration = Duration::from_secs(2);
pub(super) const MAX_IPC_RESPONSE_BYTES: usize = 4 * 1024 * 1024;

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
        format!(
            "cannot find Hyprland socket for HIS={}",
            his.to_string_lossy()
        ),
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
pub fn format_dispatch_steps(syntax: DispatchSyntax, action: &WindowAction) -> Vec<DispatchStep> {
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

/// Sends a single Socket1 IPC request with timeouts and a strict response byte cap.
pub(super) fn ipc_request_at(socket1_path: &Path, cmd: &str) -> Result<String, WmError> {
    let mut stream = UnixStream::connect(socket1_path)?;
    stream.set_read_timeout(Some(SOCKET_IO_TIMEOUT))?;
    stream.set_write_timeout(Some(SOCKET_IO_TIMEOUT))?;
    stream.write_all(cmd.as_bytes())?;

    let mut resp = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                if resp.len().saturating_add(n) > MAX_IPC_RESPONSE_BYTES {
                    return Err(WmError::InvalidResponse(format!(
                        "Hyprland Socket1 response exceeded {MAX_IPC_RESPONSE_BYTES} bytes"
                    )));
                }
                resp.extend_from_slice(&chunk[..n]);
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(WmError::Io(err)),
        }
    }

    String::from_utf8(resp)
        .map_err(|err| WmError::InvalidResponse(format!("non-UTF-8 Socket1 response: {err}")))
}

pub(super) fn detect_dispatch_syntax(socket1_path: &Path) -> DispatchSyntax {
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
