//! Shared Unix domain control IPC client protocol and socket path resolution.

use std::ffi::OsStr;
use std::fmt;
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

const MAX_RESPONSE_BYTES: usize = 4096;
const CLIENT_IO_TIMEOUT: Duration = Duration::from_secs(1);

/// Resolves the control socket path from an optional `XDG_RUNTIME_DIR` and user ID.
pub fn resolve_control_socket_path(
    xdg_runtime_dir: Option<&OsStr>,
    uid: libc::uid_t,
) -> PathBuf {
    if let Some(dir) = xdg_runtime_dir.filter(|v| !v.is_empty()) {
        return PathBuf::from(dir).join("snappy-dock.sock");
    }
    PathBuf::from(format!("/tmp/snappy-dock-{uid}.sock"))
}

/// Returns the default Unix control socket path for the current user session.
pub fn default_control_socket_path() -> PathBuf {
    // SAFETY: `geteuid` has no preconditions and always returns the caller's effective UID.
    let uid = unsafe { libc::geteuid() };
    resolve_control_socket_path(std::env::var_os("XDG_RUNTIME_DIR").as_deref(), uid)
}

/// Control commands accepted over the Unix domain socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlCommand {
    Status,
    Reload,
    Kill,
    Toggle,
}

impl ControlCommand {
    /// Returns the canonical lowercase wire representation for this command.
    pub fn as_wire(self) -> &'static str {
        match self {
            Self::Status => "status",
            Self::Reload => "reload",
            Self::Kill => "kill",
            Self::Toggle => "toggle",
        }
    }

    /// Parses a single command line (trimmed, case-insensitive).
    pub fn parse_line(line: &str) -> Option<Self> {
        match line.trim().to_ascii_lowercase().as_str() {
            "status" => Some(Self::Status),
            "reload" => Some(Self::Reload),
            "kill" => Some(Self::Kill),
            "toggle" => Some(Self::Toggle),
            _ => None,
        }
    }
}

/// Typed error returned when sending a control command to a running `snappy-dock` instance.
#[derive(Debug)]
pub enum ControlClientError {
    /// No running instance is listening at the expected socket path.
    NotRunning(PathBuf),
    /// Unexpected socket I/O error.
    Io(String),
}

impl ControlClientError {
    /// Returns `true` when the error indicates no live `snappy-dock` instance is listening.
    pub fn is_not_running(&self) -> bool {
        matches!(self, Self::NotRunning(_))
    }
}

impl fmt::Display for ControlClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotRunning(_) => write!(f, "snappy-dock: not running"),
            Self::Io(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for ControlClientError {}

/// Sends a control command to the default socket path and returns the trimmed reply.
pub fn send_control_command(cmd: ControlCommand) -> Result<String, ControlClientError> {
    send_control_command_at(&default_control_socket_path(), cmd)
}

/// Sends a control command to `path` and returns the trimmed reply.
pub fn send_control_command_at(
    path: &Path,
    cmd: ControlCommand,
) -> Result<String, ControlClientError> {
    let mut stream = UnixStream::connect(path).map_err(|err| match err.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused => {
            ControlClientError::NotRunning(path.to_path_buf())
        }
        _ => ControlClientError::Io(format!("failed to connect to {}: {err}", path.display())),
    })?;

    if let Err(err) = stream.set_read_timeout(Some(CLIENT_IO_TIMEOUT)) {
        return Err(ControlClientError::Io(format!(
            "failed to set socket read timeout: {err}"
        )));
    }
    if let Err(err) = stream.set_write_timeout(Some(CLIENT_IO_TIMEOUT)) {
        return Err(ControlClientError::Io(format!(
            "failed to set socket write timeout: {err}"
        )));
    }

    let payload = format!("{}\n", cmd.as_wire());
    stream
        .write_all(payload.as_bytes())
        .and_then(|()| stream.flush())
        .map_err(|err| {
            ControlClientError::Io(format!("failed to send '{}' command: {err}", cmd.as_wire()))
        })?;
    let _ = stream.shutdown(Shutdown::Write);

    let reply = read_bounded_reply(&mut stream).map_err(|err| {
        ControlClientError::Io(format!("failed to read response from snappy-dock: {err}"))
    })?;
    Ok(reply.trim().to_string())
}

fn read_bounded_reply(stream: &mut UnixStream) -> io::Result<String> {
    let mut buf = Vec::with_capacity(128);
    let mut chunk = [0u8; 512];

    while buf.len() < MAX_RESPONSE_BYTES {
        let remaining = MAX_RESPONSE_BYTES - buf.len();
        let read_len = chunk.len().min(remaining);
        match stream.read(&mut chunk[..read_len]) {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }

    Ok(String::from_utf8_lossy(&buf).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_socket_path_prefers_xdg_runtime_dir() {
        assert_eq!(
            resolve_control_socket_path(Some(OsStr::new("/run/user/1000")), 1000),
            PathBuf::from("/run/user/1000/snappy-dock.sock")
        );
        assert_eq!(
            resolve_control_socket_path(Some(OsStr::new("")), 1000),
            PathBuf::from("/tmp/snappy-dock-1000.sock")
        );
        assert_eq!(
            resolve_control_socket_path(None, 42),
            PathBuf::from("/tmp/snappy-dock-42.sock")
        );
    }

    #[test]
    fn command_wire_and_parse_roundtrip() {
        for cmd in [
            ControlCommand::Status,
            ControlCommand::Reload,
            ControlCommand::Kill,
            ControlCommand::Toggle,
        ] {
            assert_eq!(ControlCommand::parse_line(cmd.as_wire()), Some(cmd));
        }

        assert_eq!(
            ControlCommand::parse_line("  RELOAD \r\n"),
            Some(ControlCommand::Reload)
        );
        assert_eq!(
            ControlCommand::parse_line("ToGgLe"),
            Some(ControlCommand::Toggle)
        );
        assert_eq!(ControlCommand::parse_line(""), None);
        assert_eq!(ControlCommand::parse_line("restart"), None);
    }

    #[test]
    fn missing_socket_returns_typed_not_running_error() {
        let missing = std::env::temp_dir().join(format!(
            "snappy-core-missing-{}.sock",
            std::process::id()
        ));
        let err = send_control_command_at(&missing, ControlCommand::Status).expect_err("must fail");
        assert!(err.is_not_running());
        assert_eq!(err.to_string(), "snappy-dock: not running");
    }
}
