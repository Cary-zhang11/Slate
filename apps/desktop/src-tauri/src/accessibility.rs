use std::process::Command;
#[cfg(windows)]
use std::os::windows::process::CommandExt;

use device_console_android::accessibility::{parse_uiautomator_xml, UiNode};
use serde::Serialize;

fn adb_command() -> Command {
    let mut command = Command::new("adb");
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    command
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeView {
    pub class: String,
    pub text: String,
    pub content_desc: String,
    pub resource_id: String,
    pub bounds: String,
    pub clickable: bool,
    pub scrollable: bool,
    pub password: bool,
    pub enabled: bool,
}

impl From<UiNode> for NodeView {
    fn from(node: UiNode) -> Self {
        Self {
            class: node.class,
            text: node.text,
            content_desc: node.content_desc,
            resource_id: node.resource_id,
            bounds: node.bounds,
            clickable: node.clickable,
            scrollable: node.scrollable,
            password: node.password,
            enabled: node.enabled,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotView {
    pub serial: String,
    pub generation: u64,
    pub captured_at: u64,
    pub source: String,
    pub rotation: String,
    pub nodes: Vec<NodeView>,
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Capture an accessibility snapshot via `uiautomator dump`.
///
/// The XML is size-capped and parsed with DTD/entity declarations rejected.
/// Each snapshot gets a monotonically increasing generation; consumers must
/// reject stale generations before acting on node coordinates.
#[tauri::command]
pub fn device_console_accessibility_snapshot(
    state: tauri::State<'_, AccessibilityState>,
    serial: String,
) -> Result<SnapshotView, String> {
    if serial.trim().is_empty() {
        return Err("serial must not be empty".to_string());
    }
    let output = adb_command()
        .args(["-s", &serial, "exec-out", "uiautomator", "dump", "/dev/tty"])
        .output()
        .map_err(|error| format!("failed to run uiautomator: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("uiautomator dump failed: {}", stderr.trim()));
    }
    let xml = String::from_utf8_lossy(&output.stdout);
    let tree = parse_uiautomator_xml(&xml)?;
    let generation = state
        .generation
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        + 1;
    Ok(SnapshotView {
        serial,
        generation,
        captured_at: now_secs(),
        source: "uiautomator".to_string(),
        rotation: tree.rotation,
        nodes: tree.nodes.into_iter().map(NodeView::from).collect(),
    })
}

#[derive(Debug, Default)]
pub struct AccessibilityState {
    generation: std::sync::atomic::AtomicU64,
}
