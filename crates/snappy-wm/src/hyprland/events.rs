//! Hyprland Socket2 event line parser and bounded partial-line buffer.

use snappy_core::wm_types::WmEvent;

pub(super) const MAX_EVENT_BUFFER_BYTES: usize = 64 * 1024;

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
        "openwindow" | "fullscreen" | "configreloaded" | "monitoradded" | "monitoraddedv2"
        | "monitorremoved" | "monitorremovedv2" | "moveworkspace" | "moveworkspacev2"
        | "minimized" | "pin" => Some(WmEvent::NeedsResync),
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
            let had_partial = !self.buf.is_empty();
            self.buf.clear();
            if bytes.len() <= MAX_EVENT_BUFFER_BYTES {
                if had_partial && let Some(nl_idx) = bytes.iter().position(|&b| b == b'\n') {
                    // Discard the trailing fragment of the oversized line up through its newline.
                    self.buf.extend_from_slice(&bytes[nl_idx + 1..]);
                } else {
                    self.buf.extend_from_slice(bytes);
                }
            }
            return;
        }
        self.buf.extend_from_slice(bytes);
    }

    /// Extracts all complete newline-delimited events, keeping any trailing partial line.
    pub fn drain_events(&mut self) -> Vec<WmEvent> {
        let mut events = Vec::new();
        self.drain_events_into(&mut events);
        events
    }

    /// Appends all complete newline-delimited events into `out`, keeping any trailing partial line.
    pub fn drain_events_into(&mut self, out: &mut Vec<WmEvent>) {
        let mut start = 0;

        while let Some(rel_nl) = self.buf[start..].iter().position(|&b| b == b'\n') {
            let nl_idx = start + rel_nl;
            let line = String::from_utf8_lossy(&self.buf[start..nl_idx]);
            if let Some(ev) = parse_socket2_line(&line) {
                out.push(ev);
            }
            start = nl_idx + 1;
        }

        if start > 0 {
            self.buf.drain(..start);
        }
    }
}
