use crate::tools::{ToolDefinition, ToolRegistry};

pub const MANIFEST_VERSION: u32 = 1;

/// External MCP tool name: `slate_` prefix + snake_case, matching the MCP
/// tool-name charset `[a-zA-Z0-9_-]` (dots are not spec-safe). The internal
/// "device." namespace flattens: `device.tap` -> `slate_tap`.
pub fn external_name(internal: &str) -> String {
    let flattened = internal.strip_prefix("device.").unwrap_or(internal);
    format!("slate_{flattened}")
}

/// Internal tool name for dispatch, from an external `slate_` name. Unknown
/// names pass through unchanged so the caller can report them explicitly.
pub fn internal_name(external: &str) -> &str {
    match external.strip_prefix("slate_") {
        Some(rest) => match rest {
            "tap" => "device.tap",
            "list" => "device.list",
            "info" => "device.info",
            "screenshot" => "device.screenshot",
            other => other,
        },
        None => external,
    }
}


#[derive(Debug, Default)]
pub struct ToolManifest {
    version: u32,
    registry: ToolRegistry,
}

impl ToolManifest {
    pub fn empty() -> Self {
        Self {
            version: MANIFEST_VERSION,
            registry: ToolRegistry::default(),
        }
    }

    pub fn standard() -> Result<Self, &'static str> {
        let mut manifest = Self::empty();
        // 8 capability classes from mirroring-mcp-review §3.1:
        // capability/device, perception, gestures, apps, media, simulator,
        // control, task. Mutating scopes stay declared but IPC rejects them
        // without a GUI-granted lease.
        for (name, scope) in [
            // capability + device
            ("get_capabilities", "device.read"),
            ("device.list", "device.read"),
            ("device.info", "device.read"),
            ("connect_device", "device.write"),
            // perception (read-only)
            ("get_foreground_app", "device.read"),
            ("list_elements", "device.read"),
            ("get_mirror_stats", "device.read"),
            ("get_device_logs", "device.read"),
            // gestures (write)
            ("device.tap", "device.write"),
            ("double_tap", "device.write"),
            ("long_press", "device.write"),
            ("swipe", "device.write"),
            ("drag", "device.write"),
            ("pinch", "device.write"),
            ("go_back", "device.write"),
            ("input_text", "device.write"),
            ("set_clipboard", "device.write"),
            // apps (write)
            ("list_apps", "device.read"),
            ("resolve_app", "device.read"),
            ("launch_app", "device.write"),
            ("stop_app", "device.write"),
            ("install_app", "device.write"),
            ("uninstall_app", "device.write"),
            ("open_url", "device.write"),
            ("open_settings", "device.write"),
            // media (write except screenshot)
            ("device.screenshot", "device.read"),
            ("start_recording", "device.write"),
            ("stop_recording", "device.write"),
            // simulator (write except list)
            ("list_simulators", "device.read"),
            ("create_simulator", "device.write"),
            ("start_simulator", "device.write"),
            ("stop_simulator", "device.write"),
            ("delete_simulator", "device.write"),
            // control
            ("request_control", "control.grant"),
            ("request_human_action", "control.human"),
            ("release_control", "control.grant"),
            // extended gestures + keyboard
            ("scroll", "device.write"),
            ("rotate_device", "device.write"),
            ("press_key", "device.write"),
            ("hide_keyboard", "device.write"),
            ("screen_power", "device.write"),
            // element-based actions (use snapshot refs)
            ("tap_element", "device.write"),
            ("fill_element", "device.write"),
            ("wait_for_element", "device.read"),
            ("scroll_to_element", "device.write"),
            ("get_element", "device.read"),
            // perception extras
            ("take_screenshot", "device.read"),
            ("save_screenshot", "device.read"),
            ("get_device_issues", "device.read"),
            ("get_crash_reports", "device.read"),
            // system settings
            ("get_settings", "device.read"),
            ("set_setting", "device.write"),
            ("get_location", "device.read"),
            ("set_location", "device.write"),
            ("clear_location", "device.write"),
            ("set_appearance", "device.write"),
            // device management
            ("select_device", "device.write"),
            ("reconnect_device", "device.write"),
            ("unpair_device", "device.write"),
            // task
            ("get_task", "task.read"),
            ("cancel_task", "task.write"),
            ("batch_commands", "device.write"),
        ] {
            manifest.register(ToolDefinition::new(external_name(name), "standard tool", scope)?)?;
        }
        Ok(manifest)
    }

    pub fn version(&self) -> u32 {
        self.version
    }

    pub fn register(&mut self, tool: ToolDefinition) -> Result<(), &'static str> {
        self.registry.register(tool)
    }

    pub fn names(&self) -> Vec<&str> {
        self.registry.names()
    }

    pub fn find(&self, name: &str) -> Option<&ToolDefinition> {
        self.registry.find(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_manifest_has_stable_version() {
        let manifest = ToolManifest::standard().expect("valid manifest");
        assert_eq!(manifest.version(), 1);
    }

    #[test]
    fn tool_names_are_stably_sorted() {
        let manifest = ToolManifest::standard().expect("valid manifest");
        let names = manifest.names();
        // Registry keeps insertion order; verify coverage + stability instead
        // of hard-coding 40+ names.
        assert_eq!(names.len(), 62);
        // Registry exposes names in stable sorted order.
        assert_eq!(names[0], "slate_batch_commands");
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(sorted, names);
        assert!(names.contains(&"slate_get_capabilities"));
        assert!(names.contains(&"slate_list_elements"));
        assert!(names.contains(&"slate_request_human_action"));
        // All names carry the slate_ prefix (MCP-safe charset, no dots).
        assert!(names.iter().all(|name| name.starts_with("slate_") && !name.contains('.')));
    }

    #[test]
    fn tools_keep_required_scopes() {
        let manifest = ToolManifest::standard().expect("valid manifest");
        assert_eq!(
            manifest
                .find("slate_tap")
                .map(ToolDefinition::required_scope),
            Some("device.write")
        );
    }

    #[test]
    fn external_internal_names_round_trip() {
        assert_eq!(external_name("device.tap"), "slate_tap");
        assert_eq!(external_name("batch_commands"), "slate_batch_commands");
        assert_eq!(internal_name("slate_tap"), "device.tap");
        assert_eq!(internal_name("slate_list"), "device.list");
        assert_eq!(internal_name("slate_batch_commands"), "batch_commands");
        // Unknown names pass through unchanged for explicit reporting.
        assert_eq!(internal_name("other_tool"), "other_tool");
    }
}
