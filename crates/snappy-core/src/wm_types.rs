//! Shared window manager abstraction types (`WmCapabilities`, `WindowAction`, `WmSnapshot`, `WmEvent`).

use crate::state::{MonitorInfo, WindowInfo};

/// Capabilities exposed by the active window manager backend.
///
/// UI components (like context menus and dodge-windows logic) inspect these flags
/// to hide unsupported actions cleanly across compositors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WmCapabilities {
    pub window_geometry: bool,
    pub toggle_floating: bool,
    pub toggle_fullscreen: bool,
    pub move_to_workspace: bool,
    pub close_window: bool,
    pub focus_window: bool,
    pub workspaces: bool,
}

impl WmCapabilities {
    /// Returns a capability set with every feature enabled (e.g., Hyprland).
    pub const fn full() -> Self {
        Self {
            window_geometry: true,
            toggle_floating: true,
            toggle_fullscreen: true,
            move_to_workspace: true,
            close_window: true,
            focus_window: true,
            workspaces: true,
        }
    }

    /// Returns a minimal capability set (e.g., basic foreign-toplevel protocol).
    pub const fn minimal() -> Self {
        Self {
            window_geometry: false,
            toggle_floating: false,
            toggle_fullscreen: false,
            move_to_workspace: false,
            close_window: true,
            focus_window: true,
            workspaces: false,
        }
    }
}

/// High-level action dispatched from the dock UI to the window manager backend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WindowAction {
    Focus { id: String },
    Close { id: String },
    CloseAll { class_name: String },
    ToggleFloat { id: String },
    ToggleFullscreen { id: String },
    MoveToWorkspace { id: String, workspace_id: i32 },
    LaunchClass { class_name: String },
    LaunchCmd { cmd: String },
}

/// Complete point-in-time compositor state snapshot returned by a `WmBackend`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WmSnapshot {
    pub windows: Vec<WindowInfo>,
    pub monitors: Vec<MonitorInfo>,
    pub active_window_id: Option<String>,
    pub active_workspace_id: Option<i32>,
    pub active_monitor: Option<String>,
}

/// Incremental compositor event emitted by a `WmBackend` event stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WmEvent {
    /// Stream event requires a full `WmSnapshot` resync (e.g. `openwindow`, `fullscreen`).
    NeedsResync,
    WindowClosed {
        id: String,
    },
    ActiveWindowChanged {
        id: String,
    },
    WindowMovedWorkspace {
        id: String,
        workspace_id: i32,
    },
    WorkspaceChanged {
        workspace_id: i32,
    },
    WindowFloatingChanged {
        id: String,
        floating: bool,
    },
    WindowTitleChanged {
        id: String,
        title: String,
    },
    FocusedMonitorChanged {
        monitor: String,
        workspace_id: Option<i32>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_presets() {
        let full = WmCapabilities::full();
        assert!(full.window_geometry);
        assert!(full.toggle_floating);
        assert!(full.toggle_fullscreen);
        assert!(full.move_to_workspace);
        assert!(full.close_window);
        assert!(full.focus_window);
        assert!(full.workspaces);

        let minimal = WmCapabilities::minimal();
        assert!(!minimal.window_geometry);
        assert!(!minimal.toggle_floating);
        assert!(!minimal.toggle_fullscreen);
        assert!(!minimal.move_to_workspace);
        assert!(minimal.close_window);
        assert!(minimal.focus_window);
        assert!(!minimal.workspaces);

        assert_eq!(
            WmCapabilities::default(),
            WmCapabilities {
                window_geometry: false,
                toggle_floating: false,
                toggle_fullscreen: false,
                move_to_workspace: false,
                close_window: false,
                focus_window: false,
                workspaces: false,
            }
        );
    }

    #[test]
    fn snapshot_and_action_variants() {
        let snap = WmSnapshot::default();
        assert!(snap.windows.is_empty());
        assert!(snap.monitors.is_empty());
        assert!(snap.active_window_id.is_none());

        let action = WindowAction::MoveToWorkspace {
            id: "0x1234".to_string(),
            workspace_id: 3,
        };
        assert_eq!(
            action,
            WindowAction::MoveToWorkspace {
                id: "0x1234".to_string(),
                workspace_id: 3,
            }
        );
    }
}
