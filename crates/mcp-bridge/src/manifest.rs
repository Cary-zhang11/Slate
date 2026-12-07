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
        for (name, description, scope) in [
            // capability + device
            ("get_capabilities", "查询设备与平台能力清单（serial）", "device.read"),
            ("device.list", "列出当前连接的设备（serial）", "device.read"),
            ("device.info", "读取指定设备的详细信息（serial）", "device.read"),
            ("connect_device", "连接指定设备（serial）", "device.write"),
            // perception (read-only)
            ("get_foreground_app", "查询当前前台应用（serial）", "device.read"),
            ("list_elements", "列出界面无障碍元素（serial）", "device.read"),
            ("get_mirror_stats", "读取镜像状态及当前会话 coordinateSpace（serial）", "device.read"),
            ("get_device_logs", "读取设备运行日志（serial）", "device.read"),
            // gestures (write)
            ("device.tap", "点击屏幕坐标（serial, x, y）", "device.write"),
            ("double_tap", "双击屏幕坐标（serial, x, y）", "device.write"),
            ("long_press", "长按屏幕坐标（serial, x, y）", "device.write"),
            ("swipe", "滑动手势（serial, fromX, fromY, toX, toY）", "device.write"),
            ("drag", "拖拽手势（serial, fromX, fromY, toX, toY）", "device.write"),
            ("pinch", "双指缩放（serial, scale，可选 x/y 和 coordinateSpace）", "device.write"),
            ("go_back", "返回键（serial）", "device.write"),
            ("input_text", "输入文本（serial, text）", "device.write"),
            ("set_clipboard", "设置剪贴板内容（serial, text）", "device.write"),
            // apps (write)
            ("list_apps", "列出已安装应用（serial）", "device.read"),
            ("resolve_app", "解析应用启动组件（serial, package）", "device.read"),
            ("launch_app", "启动应用（serial, package）", "device.write"),
            ("stop_app", "停止应用（serial, package）", "device.write"),
            ("install_app", "安装 APK（serial, apkPath）", "device.write"),
            ("uninstall_app", "卸载应用（serial, package）", "device.write"),
            ("open_url", "打开链接（serial, url）", "device.write"),
            ("open_settings", "打开系统设置（serial）", "device.write"),
            // media (write except screenshot)
            ("device.screenshot", "截取当前屏幕并返回可验证的 coordinateSpace（serial）", "device.read"),
            ("start_recording", "开始录屏（serial, taskId）", "device.write"),
            ("stop_recording", "停止录屏（serial, taskId）", "device.write"),
            // simulator (write except list)
            ("list_simulators", "列出模拟器", "device.read"),
            ("create_simulator", "创建模拟器（name）", "device.write"),
            ("start_simulator", "启动模拟器（name）", "device.write"),
            ("stop_simulator", "停止模拟器（name）", "device.write"),
            ("delete_simulator", "删除模拟器（name）", "device.write"),
            // control
            ("request_control", "请求设备控制权（serial, reason）", "control.grant"),
            ("request_human_action", "请求人工操作（serial, reason）", "control.human"),
            ("release_control", "释放控制权（serial, reason）", "control.grant"),
            // extended gestures + keyboard
            ("scroll", "滚动屏幕（serial, x, y, hscroll, vscroll）", "device.write"),
            ("rotate_device", "旋转屏幕方向（serial）", "device.write"),
            ("press_key", "按下按键（serial, keycode）", "device.write"),
            ("hide_keyboard", "隐藏软键盘（serial）", "device.write"),
            ("screen_power", "开关屏幕（serial, on）", "device.write"),
            // element-based actions (use snapshot refs)
            ("tap_element", "点击无障碍元素（ref, serial）", "device.write"),
            ("fill_element", "填充元素文本（ref, text）", "device.write"),
            ("wait_for_element", "等待元素出现（ref）", "device.read"),
            ("scroll_to_element", "滚动到元素（ref）", "device.write"),
            ("get_element", "获取元素信息（ref）", "device.read"),
            // perception extras
            ("take_screenshot", "截取屏幕并返回可验证的 coordinateSpace（serial）", "device.read"),
            ("save_screenshot", "保存截图到本地（serial）", "device.read"),
            ("get_device_issues", "读取设备问题诊断（serial）", "device.read"),
            ("get_crash_reports", "读取崩溃报告（serial）", "device.read"),
            // system settings
            ("get_settings", "读取系统设置（namespace, key）", "device.read"),
            ("set_setting", "写入系统设置（namespace, key, value）", "device.write"),
            ("get_location", "读取定位（serial）", "device.read"),
            ("set_location", "设置定位（serial, lat, lng）", "device.write"),
            ("clear_location", "清除定位（serial）", "device.write"),
            ("set_appearance", "切换深色模式（serial, dark）", "device.write"),
            // device management
            ("select_device", "选择目标设备（serial）", "device.write"),
            ("reconnect_device", "重连设备（serial）", "device.write"),
            ("unpair_device", "解除设备配对（serial）", "device.write"),
            // task
            ("get_task", "查询任务状态（taskId）", "task.read"),
            ("cancel_task", "取消任务（taskId）", "task.write"),
            ("batch_commands", "批量执行命令（commands）", "device.write"),
        ] {
            manifest.register(ToolDefinition::new(external_name(name), description, scope)?)?;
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
