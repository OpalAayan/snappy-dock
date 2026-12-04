//! Window manager backends and detached launcher for Snappy Dock.

pub mod hyprland;
pub mod launcher;

pub use hyprland::{DispatchSyntax, HyprlandBackend};

use std::error::Error;
use std::fmt;
use std::io;
use std::os::unix::io::RawFd;

use snappy_core::wm_types::{WindowAction, WmCapabilities, WmEvent, WmSnapshot};

/// Errors produced by a [`WmBackend`] or the detached application launcher.
#[derive(Debug)]
pub enum WmError {
    /// Underlying I/O failure (e.g., socket connection, read/write, or file access).
    Io(io::Error),
    /// JSON deserialization failure when parsing compositor IPC responses.
    Json(serde_json::Error),
    /// A required environment variable was missing or empty.
    EnvMissing(&'static str),
    /// The compositor event stream is not connected or was closed.
    NotConnected,
    /// The compositor returned an unexpected or malformed response.
    InvalidResponse(String),
    /// Failed to resolve or spawn an application command.
    LaunchFailed(String),
}

impl fmt::Display for WmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "I/O error: {err}"),
            Self::Json(err) => write!(f, "JSON parse error: {err}"),
            Self::EnvMissing(var) => write!(f, "required environment variable '{var}' is not set"),
            Self::NotConnected => write!(f, "window manager event stream is not connected"),
            Self::InvalidResponse(msg) => write!(f, "invalid window manager response: {msg}"),
            Self::LaunchFailed(msg) => write!(f, "application launch failed: {msg}"),
        }
    }
}

impl Error for WmError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            Self::Json(err) => Some(err),
            Self::EnvMissing(_)
            | Self::NotConnected
            | Self::InvalidResponse(_)
            | Self::LaunchFailed(_) => None,
        }
    }
}

impl From<io::Error> for WmError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

impl From<serde_json::Error> for WmError {
    fn from(err: serde_json::Error) -> Self {
        Self::Json(err)
    }
}

/// Compositor / window manager backend abstraction.
pub trait WmBackend {
    /// Human-readable backend identifier (e.g., `"hyprland"`).
    fn name(&self) -> &'static str;

    /// Feature flags supported by this backend.
    fn capabilities(&self) -> WmCapabilities;

    /// Fetches a full point-in-time snapshot of windows, monitors, and focus state.
    fn snapshot(&mut self) -> Result<WmSnapshot, WmError>;

    /// Returns the raw file descriptor for the non-blocking event stream, if connected.
    fn event_fd(&self) -> Option<RawFd>;

    /// Reads all currently queued events from the non-blocking event stream.
    fn read_events(&mut self) -> Result<Vec<WmEvent>, WmError>;

    /// Re-establishes the event stream connection and clears any stale buffered data.
    fn reconnect_events(&mut self) -> Result<(), WmError>;

    /// Dispatches a window action or application launch request.
    fn dispatch(&mut self, action: WindowAction) -> Result<(), WmError>;
}
