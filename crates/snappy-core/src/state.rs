//! Central dock state model: windows, monitors, pinned apps, deduplicated dock items, and persistence.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::wm_types::{WmEvent, WmSnapshot};

/// Axis-aligned integer rectangle in logical compositor coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    /// Creates a new rectangle.
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Returns `true` if `self` and `other` have a positive-area overlap.
    ///
    /// Empty or negative-dimension rectangles never intersect.
    pub const fn intersects(&self, other: &Self) -> bool {
        if self.width <= 0 || self.height <= 0 || other.width <= 0 || other.height <= 0 {
            return false;
        }
        let self_right = self.x.saturating_add(self.width);
        let self_bottom = self.y.saturating_add(self.height);
        let other_right = other.x.saturating_add(other.width);
        let other_bottom = other.y.saturating_add(other.height);

        self.x < other_right
            && self_right > other.x
            && self.y < other_bottom
            && self_bottom > other.y
    }
}

/// Information about a single compositor window/toplevel.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WindowInfo {
    pub id: String,
    pub class_name: String,
    pub title: String,
    pub icon: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub monitor: String,
    pub workspace_id: i32,
    pub mapped: bool,
    pub hidden: bool,
    pub floating: bool,
    pub fullscreen: bool,
    pub active: bool,
}

impl WindowInfo {
    /// Returns the window's bounding rectangle.
    pub const fn rect(&self) -> Rect {
        Rect::new(self.x, self.y, self.w, self.h)
    }
}

/// Information about a physical monitor / Wayland output.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MonitorInfo {
    pub id: i32,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub scale: f64,
    pub transform: u32,
    pub active_workspace_id: i32,
    pub focused: bool,
}

impl MonitorInfo {
    /// Monitor geometry in compositor logical coordinates, accounting for `scale` and `transform`.
    ///
    /// Hyprland reports `x`/`y` in logical layout coordinates and `width`/`height` in raw physical
    /// panel pixels alongside `scale` and `transform` (odd transforms swap width and height).
    pub fn logical_rect(&self) -> Rect {
        let effective_scale = if self.scale.is_finite() && self.scale > 0.0 {
            self.scale
        } else {
            1.0
        };
        // Wayland transforms 0..=7 encode 90-degree rotations on odd values (1, 3, 5, 7);
        // modulo 2 also handles unexpected 8+ values safely without panicking.
        let (phys_w, phys_h) = if self.transform % 2 == 1 {
            (self.height.max(0), self.width.max(0))
        } else {
            (self.width.max(0), self.height.max(0))
        };
        let logical_w = (phys_w as f64 / effective_scale)
            .round()
            .clamp(0.0, i32::MAX as f64) as i32;
        let logical_h = (phys_h as f64 / effective_scale)
            .round()
            .clamp(0.0, i32::MAX as f64) as i32;
        Rect::new(self.x, self.y, logical_w, logical_h)
    }
}

/// A pinned application entry stored in `~/.config/snappy-dock/pinned`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinnedEntry {
    pub class_name: String,
    pub icon: String,
}

/// Grouped dock item representing a pinned app and/or one or more running instances.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockItem {
    pub class_name: String,
    pub icon: String,
    pub title: String,
    pub primary_window_id: Option<String>,
    pub is_pinned: bool,
    pub is_active: bool,
    pub instances: Vec<WindowInfo>,
}

impl DockItem {
    /// Number of running windows associated with this dock item.
    pub fn instance_count(&self) -> usize {
        self.instances.len()
    }

    /// Returns `true` if at least one instance is running.
    pub fn is_running(&self) -> bool {
        !self.instances.is_empty()
    }
}

/// Central dock state combining running windows, monitors, focus state, and pinned apps.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DockState {
    pub windows: Vec<WindowInfo>,
    pub monitors: Vec<MonitorInfo>,
    pub pinned: Vec<PinnedEntry>,
    pub active_window_id: Option<String>,
    pub active_workspace_id: Option<i32>,
    pub active_monitor: Option<String>,
}

impl DockState {
    /// Creates an empty `DockState`.
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces the window, monitor, and focus state from a full `WmSnapshot`.
    ///
    /// Special workspaces (`workspace_id < 0`), windows with empty `class_name`,
    /// and duplicate window IDs are filtered out. Returns `true` if the state changed.
    pub fn apply_snapshot(&mut self, snapshot: WmSnapshot) -> bool {
        let mut seen_ids = std::collections::HashSet::new();
        let mut filtered_windows: Vec<WindowInfo> = Vec::with_capacity(snapshot.windows.len());
        for w in snapshot.windows {
            if w.workspace_id < 0 || w.class_name.trim().is_empty() {
                continue;
            }
            let norm_key = strip_hex_prefix(w.id.trim()).to_ascii_lowercase();
            if !norm_key.is_empty() && !seen_ids.insert(norm_key) {
                continue;
            }
            filtered_windows.push(w);
        }

        let active_id = snapshot
            .active_window_id
            .as_deref()
            .and_then(normalize_nonempty_window_id);

        for w in &mut filtered_windows {
            w.active = active_id
                .as_deref()
                .is_some_and(|aid| window_ids_match(&w.id, aid));
        }

        let changed = self.windows != filtered_windows
            || self.monitors != snapshot.monitors
            || self.active_window_id != active_id
            || self.active_workspace_id != snapshot.active_workspace_id
            || self.active_monitor != snapshot.active_monitor;

        self.windows = filtered_windows;
        self.monitors = snapshot.monitors;
        self.active_window_id = active_id;
        self.active_workspace_id = snapshot.active_workspace_id;
        self.active_monitor = snapshot.active_monitor;
        changed
    }

    /// Applies an incremental `WmEvent` to the state. Returns `true` if anything changed.
    pub fn apply_event(&mut self, event: &WmEvent) -> bool {
        match event {
            WmEvent::NeedsResync => false,
            WmEvent::WindowClosed { id } => {
                let before = self.windows.len();
                self.windows.retain(|w| !window_ids_match(&w.id, id));
                let mut changed = self.windows.len() != before;
                if self
                    .active_window_id
                    .as_deref()
                    .is_some_and(|aid| window_ids_match(aid, id))
                {
                    self.active_window_id = None;
                    changed = true;
                }
                changed
            }
            WmEvent::ActiveWindowChanged { id } => {
                let normalized = normalize_nonempty_window_id(id);

                let mut changed = self.active_window_id != normalized;
                self.active_window_id = normalized;

                for w in &mut self.windows {
                    let is_active = self
                        .active_window_id
                        .as_deref()
                        .is_some_and(|aid| window_ids_match(&w.id, aid));
                    if w.active != is_active {
                        w.active = is_active;
                        changed = true;
                    }
                }
                changed
            }
            WmEvent::WindowMovedWorkspace { id, workspace_id } => {
                let mut changed = false;
                for w in &mut self.windows {
                    if window_ids_match(&w.id, id) && w.workspace_id != *workspace_id {
                        w.workspace_id = *workspace_id;
                        changed = true;
                    }
                }
                changed
            }
            WmEvent::WorkspaceChanged { workspace_id } => {
                if self.active_workspace_id == Some(*workspace_id) {
                    return false;
                }
                self.active_workspace_id = Some(*workspace_id);
                if let Some(active_mon) = &self.active_monitor {
                    for mon in &mut self.monitors {
                        if mon.name == *active_mon {
                            mon.active_workspace_id = *workspace_id;
                        }
                    }
                }
                true
            }
            WmEvent::WindowFloatingChanged { id, floating } => {
                let mut changed = false;
                for w in &mut self.windows {
                    if window_ids_match(&w.id, id) && w.floating != *floating {
                        w.floating = *floating;
                        changed = true;
                    }
                }
                changed
            }
            WmEvent::WindowTitleChanged { id, title } => {
                let mut changed = false;
                for w in &mut self.windows {
                    if window_ids_match(&w.id, id) && w.title != *title {
                        w.title = title.clone();
                        changed = true;
                    }
                }
                changed
            }
            WmEvent::FocusedMonitorChanged {
                monitor,
                workspace_id,
            } => {
                let mut changed = self.active_monitor.as_deref() != Some(monitor.as_str());
                self.active_monitor = Some(monitor.clone());
                if let Some(ws) = workspace_id
                    && self.active_workspace_id != Some(*ws)
                {
                    self.active_workspace_id = Some(*ws);
                    changed = true;
                }
                for mon in &mut self.monitors {
                    let focused = mon.name == *monitor;
                    if mon.focused != focused {
                        mon.focused = focused;
                        changed = true;
                    }
                    if focused
                        && let Some(ws) = workspace_id
                        && mon.active_workspace_id != *ws
                    {
                        mon.active_workspace_id = *ws;
                        changed = true;
                    }
                }
                changed
            }
        }
    }

    /// Computes the merged and deduplicated list of dock items:
    /// pinned entries first in pinned order, followed by unpinned running apps
    /// grouped case-insensitively by `class_name` in first-seen order.
    pub fn dock_items(&self) -> Vec<DockItem> {
        let mut by_class: HashMap<String, Vec<WindowInfo>> = HashMap::new();
        let mut unpinned_order: Vec<String> = Vec::new();

        for win in &self.windows {
            let key = win.class_name.to_ascii_lowercase();
            if key.is_empty() {
                continue;
            }
            by_class
                .entry(key.clone())
                .or_insert_with(|| {
                    unpinned_order.push(key);
                    Vec::new()
                })
                .push(win.clone());
        }

        let mut items = Vec::with_capacity(self.pinned.len() + unpinned_order.len());

        for entry in &self.pinned {
            let key = entry.class_name.to_ascii_lowercase();
            let instances = by_class.remove(&key).unwrap_or_default();
            let is_active = instances.iter().any(|w| w.active);
            let primary_window_id = instances.first().map(|w| w.id.clone());
            let title = instances
                .first()
                .map(|w| w.title.clone())
                .unwrap_or_else(|| entry.class_name.clone());
            let icon = if entry.icon.is_empty() {
                instances
                    .first()
                    .filter(|w| !w.icon.is_empty())
                    .map(|w| w.icon.clone())
                    .unwrap_or_else(|| entry.class_name.clone())
            } else {
                entry.icon.clone()
            };

            items.push(DockItem {
                class_name: entry.class_name.clone(),
                icon,
                title,
                primary_window_id,
                is_pinned: true,
                is_active,
                instances,
            });
        }

        for key in unpinned_order {
            if let Some(instances) = by_class.remove(&key)
                && let Some(first) = instances.first()
            {
                let is_active = instances.iter().any(|w| w.active);
                let icon = if first.icon.is_empty() {
                    first.class_name.clone()
                } else {
                    first.icon.clone()
                };
                items.push(DockItem {
                    class_name: first.class_name.clone(),
                    icon,
                    title: first.title.clone(),
                    primary_window_id: Some(first.id.clone()),
                    is_pinned: false,
                    is_active,
                    instances,
                });
            }
        }

        items
    }

    /// Loads pinned entries from newline-separated text, clearing previous pinned entries.
    pub fn load_pinned_from_str(&mut self, content: &str) -> usize {
        self.pinned.clear();
        for raw_line in content.lines() {
            let class_name = raw_line.trim();
            if class_name.is_empty() || class_name.starts_with('#') || self.is_pinned(class_name) {
                continue;
            }
            self.pinned.push(PinnedEntry {
                class_name: class_name.to_string(),
                icon: class_name.to_string(),
            });
        }
        self.pinned.len()
    }

    /// Loads pinned entries from `path`. Missing files clear `pinned` and return `Ok(0)`.
    pub fn load_pinned_from_path(&mut self, path: &Path) -> io::Result<usize> {
        match fs::read_to_string(path) {
            Ok(contents) => Ok(self.load_pinned_from_str(&contents)),
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                self.pinned.clear();
                Ok(0)
            }
            Err(err) => Err(err),
        }
    }

    /// Atomically saves the current `pinned` list to `path`, creating parent directories if needed.
    pub fn save_pinned_to_path(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("pinned");
        static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp_path = parent.join(format!(".{file_name}.tmp.{}.{seq}", std::process::id()));

        let mut out = String::new();
        for entry in &self.pinned {
            out.push_str(&entry.class_name);
            out.push('\n');
        }
        if let Err(err) = (|| -> io::Result<()> {
            let mut file = fs::File::create(&tmp_path)?;
            io::Write::write_all(&mut file, out.as_bytes())?;
            file.sync_all()?;
            fs::rename(&tmp_path, path)?;
            Ok(())
        })() {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }
        Ok(())
    }

    /// Pins `class_name` if not already pinned. Returns `true` if added.
    pub fn pin(&mut self, class_name: &str, icon: Option<&str>) -> bool {
        let trimmed = class_name.trim();
        if trimmed.is_empty() || self.is_pinned(trimmed) {
            return false;
        }
        self.pinned.push(PinnedEntry {
            class_name: trimmed.to_string(),
            icon: icon.unwrap_or(trimmed).to_string(),
        });
        true
    }

    /// Unpins `class_name` (case-insensitive). Returns `true` if an entry was removed.
    pub fn unpin(&mut self, class_name: &str) -> bool {
        let before = self.pinned.len();
        self.pinned
            .retain(|p| !p.class_name.eq_ignore_ascii_case(class_name));
        self.pinned.len() != before
    }

    /// Returns `true` if `class_name` is pinned (case-insensitive).
    pub fn is_pinned(&self, class_name: &str) -> bool {
        self.pinned
            .iter()
            .any(|p| p.class_name.eq_ignore_ascii_case(class_name))
    }

    /// Counts running windows for `class_name` (case-insensitive).
    pub fn instance_count(&self, class_name: &str) -> usize {
        self.windows
            .iter()
            .filter(|w| w.class_name.eq_ignore_ascii_case(class_name))
            .count()
    }

    /// Returns `true` if any running window for `class_name` is active.
    pub fn is_class_active(&self, class_name: &str) -> bool {
        self.windows
            .iter()
            .any(|w| w.active && w.class_name.eq_ignore_ascii_case(class_name))
    }

    /// Returns the first running window for `class_name` (case-insensitive).
    pub fn first_instance(&self, class_name: &str) -> Option<&WindowInfo> {
        self.windows
            .iter()
            .find(|w| w.class_name.eq_ignore_ascii_case(class_name))
    }

    /// Returns all running windows for `class_name` (case-insensitive).
    pub fn windows_for_class(&self, class_name: &str) -> Vec<&WindowInfo> {
        self.windows
            .iter()
            .filter(|w| w.class_name.eq_ignore_ascii_case(class_name))
            .collect()
    }

    /// Returns `true` if at least one mapped, non-hidden floating window exists on
    /// `monitor` and `workspace_id` (used for conditional Phase 4 dodge polling).
    pub fn has_floating_window_on_workspace(&self, monitor: &str, workspace_id: i32) -> bool {
        self.windows.iter().any(|w| {
            w.mapped
                && !w.hidden
                && w.floating
                && w.monitor == monitor
                && w.workspace_id == workspace_id
        })
    }

    /// Returns `true` if any mapped, non-hidden window on `monitor` and `workspace_id`
    /// intersects `dock_rect` (used for Phase 4 Dodge Windows).
    pub fn any_window_overlaps(&self, monitor: &str, workspace_id: i32, dock_rect: &Rect) -> bool {
        self.windows.iter().any(|w| {
            w.mapped
                && !w.hidden
                && w.monitor == monitor
                && w.workspace_id == workspace_id
                && w.rect().intersects(dock_rect)
        })
    }
}

/// Resolves the `pinned` file path from `XDG_CONFIG_HOME` and `HOME`.
pub fn resolve_pinned_path(
    xdg_config_home: Option<&OsStr>,
    home: Option<&OsStr>,
) -> Option<PathBuf> {
    if let Some(xdg) = xdg_config_home.filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(xdg).join("snappy-dock").join("pinned"));
    }
    home.filter(|v| !v.is_empty()).map(|h| {
        PathBuf::from(h)
            .join(".config")
            .join("snappy-dock")
            .join("pinned")
    })
}

/// Returns the default user `pinned` file path from environment variables.
pub fn default_pinned_path() -> Option<PathBuf> {
    resolve_pinned_path(
        std::env::var_os("XDG_CONFIG_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
    )
}

/// Compares two window IDs case-insensitively, ignoring optional leading `0x` / `0X`.
pub fn window_ids_match(a: &str, b: &str) -> bool {
    let sa = strip_hex_prefix(a);
    let sb = strip_hex_prefix(b);
    !sa.is_empty() && sa.eq_ignore_ascii_case(sb)
}

fn strip_hex_prefix(id: &str) -> &str {
    id.strip_prefix("0x")
        .or_else(|| id.strip_prefix("0X"))
        .unwrap_or(id)
}

fn normalize_nonempty_window_id(id: &str) -> Option<String> {
    let trimmed = id.trim();
    if trimmed.is_empty() || trimmed == "," || strip_hex_prefix(trimmed).is_empty() {
        return None;
    }
    Some(normalize_window_id(trimmed))
}

fn normalize_window_id(id: &str) -> String {
    let trimmed = id.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.starts_with("0x") || trimmed.starts_with("0X") {
        format!("0x{}", &trimmed[2..])
    } else {
        format!("0x{trimmed}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_window(id: &str, class_name: &str, title: &str, ws: i32) -> WindowInfo {
        WindowInfo {
            id: id.to_string(),
            class_name: class_name.to_string(),
            title: title.to_string(),
            icon: class_name.to_string(),
            x: 100,
            y: 100,
            w: 800,
            h: 600,
            monitor: "DP-1".to_string(),
            workspace_id: ws,
            mapped: true,
            hidden: false,
            floating: false,
            fullscreen: false,
            active: false,
        }
    }

    #[test]
    fn rect_intersection_cases() {
        let a = Rect::new(0, 0, 100, 50);
        assert!(a.intersects(&Rect::new(50, 25, 100, 50)));
        assert!(!a.intersects(&Rect::new(100, 0, 50, 50))); // touching edge
        assert!(!a.intersects(&Rect::new(0, 50, 100, 50)));
        assert!(!a.intersects(&Rect::new(10, 10, 0, 10))); // empty
        assert!(!Rect::new(10, 10, -5, 10).intersects(&a));
    }

    #[test]
    fn snapshot_filters_special_ws_and_empty_class() {
        let mut state = DockState::new();
        let snap = WmSnapshot {
            windows: vec![
                make_window("0xAA", "kitty", "Term", 1),
                make_window("0xBB", "", "EmptyClass", 1),
                make_window("0xCC", "spotify", "SpecialWS", -99),
            ],
            monitors: vec![MonitorInfo {
                id: 0,
                name: "DP-1".to_string(),
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
                scale: 1.0,
                transform: 0,
                active_workspace_id: 1,
                focused: true,
            }],
            active_window_id: Some("aa".to_string()),
            active_workspace_id: Some(1),
            active_monitor: Some("DP-1".to_string()),
        };

        assert!(state.apply_snapshot(snap));
        assert_eq!(state.windows.len(), 1);
        assert_eq!(state.windows[0].id, "0xAA");
        assert!(state.windows[0].active);
        assert_eq!(state.active_window_id.as_deref(), Some("0xaa"));
    }

    #[test]
    fn incremental_events_match_legacy_behavior() {
        let mut state = DockState::new();
        state.apply_snapshot(WmSnapshot {
            windows: vec![
                make_window("0xAA", "kitty", "Term", 1),
                make_window("0xBB", "firefox", "Browser", 1),
            ],
            monitors: vec![MonitorInfo {
                id: 0,
                name: "DP-1".to_string(),
                active_workspace_id: 1,
                focused: true,
                ..MonitorInfo::default()
            }],
            active_window_id: Some("0xAA".to_string()),
            active_workspace_id: Some(1),
            active_monitor: Some("DP-1".to_string()),
        });

        assert!(state.apply_event(&WmEvent::ActiveWindowChanged {
            id: "BB".to_string()
        }));
        assert!(!state.windows[0].active);
        assert!(state.windows[1].active);

        assert!(state.apply_event(&WmEvent::WindowMovedWorkspace {
            id: "bb".to_string(),
            workspace_id: 3,
        }));
        assert_eq!(state.windows[1].workspace_id, 3);

        assert!(state.apply_event(&WmEvent::WindowFloatingChanged {
            id: "0xbb".to_string(),
            floating: true,
        }));
        assert!(state.windows[1].floating);

        assert!(state.apply_event(&WmEvent::WindowTitleChanged {
            id: "BB".to_string(),
            title: "Docs — Nightly".to_string(),
        }));
        assert_eq!(state.windows[1].title, "Docs — Nightly");
        assert!(!state.apply_event(&WmEvent::WindowTitleChanged {
            id: "0xbb".to_string(),
            title: "Docs — Nightly".to_string(),
        }));
        assert!(!state.apply_event(&WmEvent::WindowTitleChanged {
            id: "0xdead".to_string(),
            title: "Missing".to_string(),
        }));

        assert!(state.apply_event(&WmEvent::WindowClosed {
            id: "AA".to_string()
        }));
        assert_eq!(state.windows.len(), 1);
        assert_eq!(state.windows[0].id, "0xBB");

        assert!(!state.apply_event(&WmEvent::WindowClosed {
            id: "DEAD".to_string()
        }));
    }

    #[test]
    fn dock_items_merge_pinned_and_deduplicate_unpinned() {
        let mut state = DockState::new();
        state.pin("Firefox", Some("firefox-icon"));
        state.pin("dev.zed.Zed", None);

        let mut f1 = make_window("0x01", "firefox", "Tab 1", 1);
        f1.active = false;
        let mut f2 = make_window("0x02", "Firefox", "Tab 2", 2);
        f2.active = true;
        let k1 = make_window("0x03", "kitty", "Shell 1", 1);
        let k2 = make_window("0x04", "kitty", "Shell 2", 1);
        let c1 = make_window("0x05", "code", "Editor", 1);

        state.windows = vec![f1, f2, k1, k2, c1];

        let items = state.dock_items();
        assert_eq!(items.len(), 4);

        // Pinned first, in pinned order
        assert_eq!(items[0].class_name, "Firefox");
        assert!(items[0].is_pinned);
        assert!(items[0].is_active);
        assert_eq!(items[0].instance_count(), 2);
        assert_eq!(items[0].icon, "firefox-icon");

        assert_eq!(items[1].class_name, "dev.zed.Zed");
        assert!(items[1].is_pinned);
        assert!(!items[1].is_running());
        assert_eq!(items[1].instance_count(), 0);

        // Unpinned deduplicated in first-seen order
        assert_eq!(items[2].class_name, "kitty");
        assert!(!items[2].is_pinned);
        assert_eq!(items[2].instance_count(), 2);

        assert_eq!(items[3].class_name, "code");
        assert!(!items[3].is_pinned);
        assert_eq!(items[3].instance_count(), 1);
    }

    #[test]
    fn pinned_round_trip_and_dedup() {
        let mut state = DockState::new();
        let count = state.load_pinned_from_str("\nfirefox\nkitty\nFIREFOX\n  \ndev.zed.Zed\n");
        assert_eq!(count, 3);
        assert!(state.is_pinned("Firefox"));
        assert!(!state.pin("KITTY", None));
        assert!(state.unpin("firefox"));
        assert!(!state.is_pinned("firefox"));

        let temp_dir =
            std::env::temp_dir().join(format!("snappy_core_test_pinned_{}", std::process::id()));
        let pinned_path = temp_dir.join("nested").join("pinned");
        state.save_pinned_to_path(&pinned_path).unwrap();

        let mut loaded = DockState::new();
        let loaded_count = loaded.load_pinned_from_path(&pinned_path).unwrap();
        assert_eq!(loaded_count, 2);
        assert_eq!(loaded.pinned[0].class_name, "kitty");
        assert_eq!(loaded.pinned[1].class_name, "dev.zed.Zed");

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn overlap_and_floating_queries() {
        let mut state = DockState::new();
        let mut tiled = make_window("0x1", "kitty", "Term", 1);
        tiled.x = 0;
        tiled.y = 0;
        tiled.w = 1920;
        tiled.h = 1000;

        let mut hidden_float = make_window("0x2", "pavucontrol", "Vol", 1);
        hidden_float.floating = true;
        hidden_float.hidden = true;
        hidden_float.x = 800;
        hidden_float.y = 1020;
        hidden_float.w = 300;
        hidden_float.h = 60;

        state.windows = vec![tiled, hidden_float];
        let dock_rect = Rect::new(700, 1020, 520, 60);
        assert!(!state.any_window_overlaps("DP-1", 1, &dock_rect));
        assert!(!state.has_floating_window_on_workspace("DP-1", 1));

        state.windows[1].hidden = false;
        assert!(state.any_window_overlaps("DP-1", 1, &dock_rect));
        assert!(state.has_floating_window_on_workspace("DP-1", 1));
    }

    #[test]
    fn monitor_logical_rect_handles_scale_and_rotation() {
        let mut mon = MonitorInfo {
            id: 0,
            name: "eDP-1".to_string(),
            x: 100,
            y: 50,
            width: 1920,
            height: 1200,
            scale: 1.2,
            transform: 0,
            active_workspace_id: 1,
            focused: true,
        };
        assert_eq!(mon.logical_rect(), Rect::new(100, 50, 1600, 1000));

        // 90-degree rotation swaps physical dimensions before dividing by scale.
        mon.transform = 1;
        assert_eq!(mon.logical_rect(), Rect::new(100, 50, 1000, 1600));

        // 180-degree rotation keeps orientation.
        mon.transform = 2;
        assert_eq!(mon.logical_rect(), Rect::new(100, 50, 1600, 1000));

        // Invalid/zero scale falls back to 1.0.
        mon.transform = 0;
        mon.scale = 0.0;
        assert_eq!(mon.logical_rect(), Rect::new(100, 50, 1920, 1200));

        // Negative, NaN, and Inf scales fall back safely to 1.0; negative coords preserved.
        mon.x = -1920;
        mon.y = -1080;
        for bad_scale in [-1.5, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            mon.scale = bad_scale;
            assert_eq!(mon.logical_rect(), Rect::new(-1920, -1080, 1920, 1200));
        }

        // All Wayland transforms 0..=7 plus out-of-range 8+ never panic.
        mon.scale = 1.0;
        for t in 0..=9 {
            mon.transform = t;
            let r = mon.logical_rect();
            if t % 2 == 1 {
                assert_eq!(r, Rect::new(-1920, -1080, 1200, 1920));
            } else {
                assert_eq!(r, Rect::new(-1920, -1080, 1920, 1200));
            }
        }
        mon.transform = u32::MAX;
        assert_eq!(mon.logical_rect(), Rect::new(-1920, -1080, 1200, 1920));
    }

    #[test]
    fn negative_monitor_overlap_and_duplicate_window_ids() {
        let mut state = DockState::new();
        let mut left_win = make_window("0xAA", "Firefox", "Left", 1);
        left_win.monitor = "DP-2".to_string();
        left_win.x = -1920;
        left_win.y = -60;
        left_win.w = 1920;
        left_win.h = 1080;

        // Duplicate window ID in snapshot ("aa" vs "0xAA") is deduplicated.
        let dup_win = make_window("aa", "firefox", "Duplicate", 1);
        state.apply_snapshot(WmSnapshot {
            windows: vec![left_win, dup_win],
            monitors: vec![MonitorInfo {
                id: 1,
                name: "DP-2".to_string(),
                x: -1920,
                y: -60,
                width: 1920,
                height: 1080,
                scale: 1.0,
                transform: 0,
                active_workspace_id: 1,
                focused: true,
            }],
            active_window_id: Some("0Xaa".to_string()),
            active_workspace_id: Some(1),
            active_monitor: Some("DP-2".to_string()),
        });
        assert_eq!(state.windows.len(), 1);
        assert!(state.windows[0].active);
        assert_eq!(state.instance_count("FIREFOX"), 1);

        // Negative-coordinate overlap detection on left/above monitor, no false positive on primary.
        let left_dock = Rect::new(-1200, 960, 480, 60);
        let primary_dock = Rect::new(0, 1020, 480, 60);
        assert!(state.any_window_overlaps("DP-2", 1, &left_dock));
        assert!(!state.any_window_overlaps("DP-2", 1, &primary_dock));

        // Blank / "0x" / "," active window IDs normalize to None cleanly.
        assert!(state.apply_event(&WmEvent::ActiveWindowChanged {
            id: "0x".to_string()
        }));
        assert_eq!(state.active_window_id, None);
        assert!(!state.windows[0].active);
        assert!(!state.apply_event(&WmEvent::ActiveWindowChanged {
            id: ",".to_string()
        }));
    }

    #[test]
    fn pinned_ignores_comments_and_window_closed_clears_active_id() {
        let mut state = DockState::new();
        let count = state.load_pinned_from_str(
            "# Pinned apps\n  # indented comment\nfirefox\n\nkitty\n# trailing\n",
        );
        assert_eq!(count, 2);
        assert!(state.is_pinned("firefox"));
        assert!(state.is_pinned("kitty"));
        assert!(!state.is_pinned("# Pinned apps"));

        state
            .windows
            .push(make_window("0xabc", "kitty", "Shell", 1));
        assert!(state.apply_event(&WmEvent::ActiveWindowChanged {
            id: "0xabc".to_string()
        }));
        assert_eq!(state.active_window_id.as_deref(), Some("0xabc"));

        assert!(state.apply_event(&WmEvent::WindowClosed {
            id: "abc".to_string()
        }));
        assert_eq!(state.active_window_id, None);
        assert!(state.windows.is_empty());
    }
}
