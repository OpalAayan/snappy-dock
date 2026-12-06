//! JSON snapshot deserialization for Hyprland Socket1 responses (`j/clients`, `j/activewindow`, `j/monitors`).

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer};
use snappy_core::state::{MonitorInfo, WindowInfo, window_ids_match};
use snappy_core::wm_types::WmSnapshot;

use crate::WmError;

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
pub(super) struct HyprClient {
    #[serde(default)]
    pub(super) address: String,
    #[serde(default)]
    pub(super) class: String,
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
