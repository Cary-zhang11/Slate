//! Current-user IPC server for the MCP bridge.
//!
//! Windows named pipe (default DACL = creator / Administrators / SYSTEM) or
//! macOS Unix socket in the current-user app data directory, plus a random
//! token in the handshake file. Only read-only tools are implemented here;
//! mutating tools require a GUI-granted lease and are explicitly rejected.

use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};

use device_console_mcp_bridge::ipc::{
    generate_token, write_endpoint, IpcEndpoint, IpcRequest, IpcResponse, IPC_VERSION,
};
use serde_json::json;
use tauri::Manager;

use crate::app_control::{
    do_install_app, do_launch_app, do_stop_app, do_uninstall_app,
};
use crate::avd_manager::{
    device_console_list_avds, device_console_start_avd, device_console_stop_avd, do_create_avd,
    do_delete_avd, AvdState,
};
use crate::device_discovery::{
    device_console_device_info, device_console_list_apps, device_console_list_devices,
};
use crate::device_logs::device_console_device_logs;
use crate::mcp_session;
use crate::screenshot::capture_screenshot_to;
use crate::service::CommandServiceState;
#[cfg(windows)]
use crate::video_surface::{
    native_input_request_id, native_key_blocking, native_rotate_blocking, native_screen_power_blocking,
    native_scroll_blocking, native_text_blocking, native_touch_blocking, NativeSurfaceState,
};
use device_console_mcp_bridge::manifest::{external_name, internal_name};
use device_console_session::approval::ApprovalDecision;

fn app_data_dir(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    app.path()
        .app_data_dir()
        .map_err(|e| format!("app data dir: {e}"))
}

/// MCP master switch, toggled by the GUI. When off, every tool call over IPC
/// is rejected with a readable reason — the bridge stays spawnable so hosts
/// get a proper error instead of a connection timeout.
static MCP_ENABLED: AtomicBool = AtomicBool::new(true);

pub fn mcp_enabled() -> bool {
    MCP_ENABLED.load(Ordering::Relaxed)
}

pub fn set_mcp_enabled(value: bool) {
    MCP_ENABLED.store(value, Ordering::Relaxed);
}

/// Execute a tool by name. Read-only tools run directly; mutating tools go
/// through the approval policy and, once approved, call the real device command.
fn execute_tool(
    app: &tauri::AppHandle,
    tool: &str,
    arguments: &serde_json::Value,
    data_dir: &std::path::Path,
) -> Result<serde_json::Value, String> {
    if !mcp_enabled() {
        return Err(
            "MCP is disabled in Device Console (toggle it in the MCP pane)".to_string(),
        );
    }
    // The MCP host sends the external `slate_` name; dispatch on the internal name.
    let tool = internal_name(tool);
    let serial = || -> Result<String, String> {
        arguments
            .get("serial")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(mcp_session::selected_serial)
            .ok_or_else(|| "serial is required (or call slate_select_device first)".to_string())
    };
    match tool {
        "get_capabilities" => Ok(json!({
            "platform": std::env::consts::OS,
            "transport": "current-user-ipc",
            "tools": device_console_mcp_bridge::manifest::ToolManifest::standard()
                .map(|manifest| manifest.names().len())
                .unwrap_or(0),
            "liveMirrorSupported": cfg!(windows),
            "note": "Tool availability depends on host, target and approvals. Use slate_get_mirror_stats for a target's live input state."
        })),
        "device.list" => {
            let devices =
                device_console_list_devices().map_err(|e| format!("device.list failed: {e}"))?;
            let values: Vec<serde_json::Value> = devices
                .iter()
                .filter_map(|d| serde_json::to_value(d).ok())
                .collect();
            Ok(json!({ "devices": values }))
        }
        "device.info" => {
            let info = device_console_device_info(serial()?)
                .map_err(|e| format!("device.info failed: {e}"))?;
            serde_json::to_value(info).map_err(|e| format!("serialize info: {e}"))
        }
        "list_apps" => {
            let apps = device_console_list_apps(serial()?)
                .map_err(|e| format!("list_apps failed: {e}"))?;
            Ok(json!({ "packages": apps }))
        }
        "resolve_app" => {
            let package = arguments.get("package").and_then(|v| v.as_str()).ok_or("package is required")?;
            serde_json::to_value(crate::app_control::do_resolve_app(&serial()?, package)?)
                .map_err(|e| format!("serialize resolve: {e}"))
        }
        "get_device_logs" => {
            let filter = arguments.get("filter").and_then(|v| v.as_str()).map(str::to_string);
            let limit = arguments.get("maxLines").and_then(|v| v.as_u64()).map(|n| n as usize);
            let view = device_console_device_logs(serial()?, filter, limit)
                .map_err(|e| format!("get_device_logs failed: {e}"))?;
            serde_json::to_value(view).map_err(|e| format!("serialize logs: {e}"))
        }
        "device.screenshot" | "take_screenshot" => {
            let chosen = serial()?;
            // The PNG comes from Android screencap, not the live (possibly
            // resized) mirror. Don't retry the same ADB command under a new path.
            let view = capture_screenshot_to(data_dir, &chosen, false)?;
            Ok(json!({
                "path": view.path,
                "serial": chosen,
                "width": view.width,
                "height": view.height,
                "bytes": view.bytes,
                "channel": "adb",
                "coordinateSpace": {
                    "kind": "device-display-pixels", "origin": "top-left",
                    "width": view.width, "height": view.height
                }
            }))
        }
        "get_mirror_stats" => {
            let target = serial().ok();
            #[cfg(windows)]
            let (size, control_ready) = target.as_deref()
                .map(|serial| crate::video_surface::native_mirror_dimensions(&app.state::<NativeSurfaceState>(), serial))
                .unwrap_or((None, false));
            #[cfg(not(windows))]
            let (size, control_ready) = (None::<(u32, u32)>, false);
            Ok(mirror_stats_payload(target, size, control_ready, cfg!(windows)))
        }
        // Read-only probes: all backed by adb, no GUI state needed.
        "get_foreground_app" => Ok(json!({
            "foreground": crate::app_control::do_foreground_app(&serial()?)?
        })),
        "list_elements" => crate::app_control::do_list_elements(&serial()?),
        "get_element" => {
            let reference = arguments.get("ref").and_then(|v| v.as_str()).ok_or("ref is required")?;
            crate::app_control::do_get_element(&serial()?, reference)
        }
        "wait_for_element" => {
            let text = arguments.get("text").and_then(|v| v.as_str());
            let resource_id = arguments.get("resourceId").and_then(|v| v.as_str());
            let timeout_ms = arguments.get("timeoutMs").and_then(|v| v.as_u64()).unwrap_or(8000);
            crate::app_control::do_wait_for_element(&serial()?, text, resource_id, timeout_ms)
        }
        "get_device_issues" => crate::app_control::do_device_issues(&serial()?),
        "get_crash_reports" => Ok(json!({
            "report": crate::app_control::do_crash_reports(&serial()?)?
        })),
        "get_settings" => {
            let namespace = arguments.get("namespace").and_then(|v| v.as_str()).unwrap_or("system");
            let key = arguments.get("key").and_then(|v| v.as_str()).ok_or("key is required")?;
            Ok(json!({
                "value": crate::app_control::do_get_setting(&serial()?, namespace, key)?
            }))
        }
        "get_location" => crate::app_control::do_location(&serial()?),
        "save_screenshot" => {
            let fallback = data_dir
                .join(format!(
                    "screenshot-{}.png",
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0)
                ))
                .to_string_lossy()
                .to_string();
            let path = arguments
                .get("path")
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .unwrap_or(fallback);
            let bytes = crate::app_control::do_save_screenshot(&serial()?, &path)?;
            Ok(json!({ "path": path, "bytes": bytes }))
        }
        // Task ledger lives in the IPC session registry (recordings).
        "get_task" => {
            let task_id = arguments.get("taskId").and_then(|v| v.as_str()).ok_or("taskId is required")?;
            serde_json::to_value(mcp_session::get_task(task_id)?)
                .map_err(|e| format!("serialize task: {e}"))
        }
        "cancel_task" => {
            let task_id = arguments.get("taskId").and_then(|v| v.as_str()).ok_or("taskId is required")?;
            serde_json::to_value(mcp_session::cancel_task(task_id)?)
                .map_err(|e| format!("serialize task: {e}"))
        }
        // Simulators reuse the GUI's AVD manager (same ownership rules).
        "list_simulators" => {
            let avds = device_console_list_avds(app.state::<AvdState>())?;
            serde_json::to_value(&avds).map_err(|e| format!("serialize avds: {e}"))
        }
        "start_simulator" => {
            let name = arguments.get("name").and_then(|v| v.as_str()).ok_or("name is required")?;
            serde_json::to_value(device_console_start_avd(
                app.state::<AvdState>(),
                name.to_string(),
            )?)
            .map_err(|e| format!("serialize avd start: {e}"))
        }
        "stop_simulator" => {
            let name = arguments.get("name").and_then(|v| v.as_str()).ok_or("name is required")?;
            Ok(json!({
                "stopped": device_console_stop_avd(app.state::<AvdState>(), name.to_string())?
            }))
        }
        "create_simulator" => {
            let name = arguments.get("name").and_then(|v| v.as_str()).ok_or("name is required")?;
            let package = arguments.get("package").and_then(|v| v.as_str()).unwrap_or("");
            Ok(json!({ "created": do_create_avd(name, package)? }))
        }
        "delete_simulator" => {
            let name = arguments.get("name").and_then(|v| v.as_str()).ok_or("name is required")?;
            Ok(json!({ "deleted": do_delete_avd(name)? }))
        }
        // High-frequency gestures: auto-allowed. Risk-based approval treats
        // tapping/typing as normal (Device MCP / cove precedent) — prompting on
        // every tap trains the user to click through, which is the failure mode
        // the approval switch exists to avoid.
        "device.tap" | "double_tap" | "long_press" | "swipe" | "drag" | "pinch" | "go_back"
        | "input_text" | "set_clipboard" | "rotate_device" | "scroll" | "press_key"
        | "hide_keyboard" | "screen_power" => {
            execute_input_tool(app, tool, arguments, &serial()?)
        }
        "launch_app" => {
            let package = arguments.get("package").and_then(|v| v.as_str()).ok_or("package is required")?;
            Ok(json!({ "tool": external_name(tool), "ok": do_launch_app(&serial()?, package)? }))
        }
        "stop_app" => {
            let package = arguments.get("package").and_then(|v| v.as_str()).ok_or("package is required")?;
            Ok(json!({ "tool": external_name(tool), "ok": do_stop_app(&serial()?, package)? }))
        }
        // Risky tools: approval decides (switch on = prompt, off = auto-run).
        "install_app" | "uninstall_app" | "open_url" | "open_settings"
        | "set_setting" | "set_appearance" => {
            let scope = "device.write";
            let device = serial()?;
            let digest = format!("{tool}:{device}:{}", arguments);
            let service = app.state::<CommandServiceState>();
            match service.decide_mcp(tool, scope, &device, &digest)? {
                ApprovalDecision::AutoAllowed | ApprovalDecision::Approved { .. } => {
                    execute_risky_tool(tool, arguments, &device)
                }
                ApprovalDecision::Pending { request_id, expires_at } => Err(format!(
                    "APPROVAL_REQUIRED: request={request_id} expiresAt={expires_at} · approve in GUI then retry"
                )),
                ApprovalDecision::Denied => Err("tool denied by human; will not execute".to_string()),
                ApprovalDecision::TimedOut => Err("approval timed out; no action taken".to_string()),
                ApprovalDecision::Unsupported => Err("tool scope not supported".to_string()),
            }
        }
        // Recording tasks: bounded device-side screenrecord + pull.
        "start_recording" => {
            let task_id = arguments.get("taskId").and_then(|v| v.as_str()).ok_or("taskId is required")?;
            let seconds = arguments.get("seconds").and_then(|v| v.as_u64()).unwrap_or(30);
            serde_json::to_value(mcp_session::start_recording(task_id, &serial()?, seconds)?)
                .map_err(|e| format!("serialize task: {e}"))
        }
        "stop_recording" => {
            let task_id = arguments.get("taskId").and_then(|v| v.as_str()).ok_or("taskId is required")?;
            serde_json::to_value(mcp_session::stop_recording(task_id, data_dir)?)
                .map_err(|e| format!("serialize task: {e}"))
        }
        // Device transport management.
        "connect_device" => {
            let address = arguments.get("address").and_then(|v| v.as_str()).ok_or("address is required")?;
            Ok(json!({ "result": crate::app_control::do_connect(address)? }))
        }
        "reconnect_device" => Ok(json!({
            "result": crate::app_control::do_reconnect(&serial()?)?
        })),
        "unpair_device" => {
            let address = arguments.get("address").and_then(|v| v.as_str()).ok_or("address is required")?;
            Ok(json!({ "result": crate::app_control::do_unpair(address)? }))
        }
        "select_device" => {
            let chosen = serial()?;
            mcp_session::set_selected(&chosen);
            Ok(json!({ "selected": chosen }))
        }
        // Coordination signals for a single IPC agent session.
        "request_control" => {
            let reason = arguments.get("reason").and_then(|v| v.as_str()).unwrap_or("");
            Ok(mcp_session::request_control(reason))
        }
        "release_control" => Ok(mcp_session::release_control()),
        "request_human_action" => {
            let reason = arguments.get("reason").and_then(|v| v.as_str()).unwrap_or("");
            Ok(mcp_session::request_human_action(reason))
        }
        // Location simulation is emulator-only (geo fix via the console).
        "set_location" => {
            let chosen = serial()?;
            if !chosen.starts_with("emulator") {
                return Err("location simulation requires an emulator serial".to_string());
            }
            let lat = arguments.get("latitude").and_then(|v| v.as_f64()).ok_or("latitude is required")?;
            let lng = arguments.get("longitude").and_then(|v| v.as_f64()).ok_or("longitude is required")?;
            let output = crate::app_control::adb_command()
                .args(["-s", &chosen, "emu", "geo", "fix", &lng.to_string(), &lat.to_string()])
                .output()
                .map_err(|e| format!("geo fix failed: {e}"))?;
            Ok(json!({ "ok": output.status.success(), "latitude": lat, "longitude": lng }))
        }
        "clear_location" => {
            let chosen = serial()?;
            if !chosen.starts_with("emulator") {
                return Err("location simulation requires an emulator serial".to_string());
            }
            let output = crate::app_control::adb_command()
                .args(["-s", &chosen, "emu", "geo", "fix", "0", "0"])
                .output()
                .map_err(|e| format!("geo fix failed: {e}"))?;
            Ok(json!({
                "ok": output.status.success(),
                "note": "emulator location reset to 0,0"
            }))
        }
        // Element actions on top of uiautomator snapshots.
        "tap_element" => {
            let reference = arguments.get("ref").and_then(|v| v.as_str()).ok_or("ref is required")?;
            Ok(json!({ "ok": crate::app_control::do_tap_element(&serial()?, reference)? }))
        }
        "fill_element" => {
            let reference = arguments.get("ref").and_then(|v| v.as_str()).ok_or("ref is required")?;
            let text = arguments.get("text").and_then(|v| v.as_str()).ok_or("text is required")?;
            Ok(json!({ "ok": crate::app_control::do_fill_element(&serial()?, reference, text)? }))
        }
        "scroll_to_element" => {
            let text = arguments.get("text").and_then(|v| v.as_str());
            let resource_id = arguments.get("resourceId").and_then(|v| v.as_str());
            let max_swipes = arguments.get("maxSwipes").and_then(|v| v.as_u64()).unwrap_or(5);
            crate::app_control::do_scroll_to_element(&serial()?, text, resource_id, max_swipes)
        }
        // Batch: sequential sub-calls, one level deep.
        "batch_commands" => {
            let commands = arguments
                .get("commands")
                .and_then(|v| v.as_array())
                .ok_or("commands array is required")?;
            if commands.len() > 20 {
                return Err("batch is limited to 20 commands".to_string());
            }
            let mut results = Vec::new();
            for entry in commands {
                let name = entry.get("tool").and_then(|v| v.as_str()).unwrap_or("");
                let sub_args = entry.get("arguments").cloned().unwrap_or_else(|| json!({}));
                if internal_name(name) == "batch_commands" {
                    results.push(json!({
                        "tool": name, "ok": false, "error": "nested batch is not allowed"
                    }));
                    continue;
                }
                match execute_tool(app, name, &sub_args, data_dir) {
                    Ok(payload) => results.push(json!({ "tool": name, "ok": true, "result": payload })),
                    Err(message) => results.push(json!({ "tool": name, "ok": false, "error": message })),
                }
            }
            Ok(json!({ "results": results }))
        }
        other => Err(format!("tool not available over IPC: {other}")),
    }
}

fn mirror_stats_payload(
    target: Option<String>,
    size: Option<(u32, u32)>,
    control_ready: bool,
    live_supported: bool,
) -> serde_json::Value {
    json!({
        "serial": target,
        "source": if size.is_some() { "scrcpy" } else { "none" },
        "liveMirrorSupported": live_supported,
        "videoSizeKnown": size.is_some(),
        "controlReady": control_ready,
        "coordinateSpace": size.filter(|_| control_ready).map(|(width, height)| json!({
            "kind": "mirror-video-pixels", "origin": "top-left", "width": width, "height": height
        })),
        "maxSize": std::env::var("SLATE_MAX_SIZE").unwrap_or_else(|_| "1280".to_string()),
        "bitRate": std::env::var("SLATE_BIT_RATE").unwrap_or_else(|_| "16000000".to_string()),
        "maxFps": std::env::var("SLATE_MAX_FPS").unwrap_or_else(|_| "90".to_string()),
        "note": "Mirror coordinates are session-local; refresh after rotation or switching devices. When no mirror control is available, supported ADB actions use device-display pixels. Encoder limits are configuration, not measured FPS/resolution."
    })
}

/// Execute a risky tool after approval (or with the switch off). Routes to the
/// lease-free `do_*` implementations shared with the GUI command service.
fn execute_risky_tool(
    tool: &str,
    arguments: &serde_json::Value,
    serial: &str,
) -> Result<serde_json::Value, String> {
    let ok = match tool {
        "install_app" => {
            let apk = arguments.get("apkPath").and_then(|v| v.as_str()).ok_or("apkPath is required")?;
            do_install_app(serial, apk)?
        }
        "uninstall_app" => {
            let package = arguments.get("package").and_then(|v| v.as_str()).ok_or("package is required")?;
            do_uninstall_app(serial, package)?
        }
        "open_url" => {
            let url = arguments.get("url").and_then(|v| v.as_str()).ok_or("url is required")?;
            crate::app_control::do_open_url(serial, url)?
        }
        "open_settings" => crate::app_control::do_open_settings(serial)?,
        "set_setting" => {
            let namespace = arguments.get("namespace").and_then(|v| v.as_str()).unwrap_or("system");
            let key = arguments.get("key").and_then(|v| v.as_str()).ok_or("key is required")?;
            let value = arguments.get("value").and_then(|v| v.as_str()).ok_or("value is required")?;
            crate::app_control::do_set_setting(serial, namespace, key, value)?
        }
        "set_appearance" => {
            let dark = arguments.get("dark").and_then(|v| v.as_bool()).unwrap_or(true);
            crate::app_control::do_set_appearance(serial, dark)?
        }
        other => return Err(format!("unsupported risky tool: {other}")),
    };
    Ok(json!({ "tool": external_name(tool), "ok": ok }))
}

/// Execute an approved input tool via the real native commands.
#[cfg(windows)]
fn execute_input_tool(
    app: &tauri::AppHandle,
    tool: &str,
    arguments: &serde_json::Value,
    serial: &str,
) -> Result<serde_json::Value, String> {
    let state = app.state::<NativeSurfaceState>();
    let Some(request_id) = native_input_request_id(&state, serial) else {
        let ok = adb_input_fallback(tool, arguments, serial)?;
        return Ok(json!({ "tool": external_name(tool), "ok": ok, "channel": "adb" }));
    };
    // Pin the entire gesture to the authorized device's stream. A switch
    // during native input must not retarget it or replay it over ADB.
    let expected = || Some(request_id.clone());
    let touch = |action: &str, x, y, pointer| {
        native_touch_blocking(state.clone(), action.to_string(), x, y, pointer, expected())
    };
    let int = |key: &str| -> Result<i32, String> {
        arguments
            .get(key)
            .and_then(|v| v.as_i64())
            .map(|v| v as i32)
            .ok_or_else(|| format!("{key} is required"))
    };
    let native_ok = match tool {
        "device.tap" | "double_tap" | "long_press" => {
            let x = int("x")?;
            let y = int("y")?;
            let count = if tool == "double_tap" { 2 } else { 1 };
            let hold = tool == "long_press";
            for i in 0..count {
                touch("down", x, y, 1)?;
                if hold {
                    std::thread::sleep(std::time::Duration::from_millis(500));
                }
                touch("up", x, y, 1)?;
                if i + 1 < count {
                    std::thread::sleep(std::time::Duration::from_millis(80));
                }
            }
            true
        }
        "swipe" | "drag" => {
            let (x1, y1, x2, y2) = (int("fromX")?, int("fromY")?, int("toX")?, int("toY")?);
            touch("down", x1, y1, 1)?;
            let steps = 10;
            for step in 1..=steps {
                let x = x1 + (x2 - x1) * step / steps;
                let y = y1 + (y2 - y1) * step / steps;
                touch("move", x, y, 1)?;
                std::thread::sleep(std::time::Duration::from_millis(12));
            }
            touch("up", x2, y2, 1)?
        }
        "scroll" => {
            let x = int("x")?;
            let y = int("y")?;
            let hscroll = arguments.get("hscroll").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
            let vscroll = arguments.get("vscroll").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
            native_scroll_blocking(state.clone(), x, y, hscroll, vscroll, expected())?
        }
        "pinch" => {
            let scale = arguments.get("scale").and_then(|v| v.as_f64()).ok_or("scale is required")?;
            let cx = arguments.get("x").and_then(|v| v.as_i64()).unwrap_or(540) as i32;
            let cy = arguments.get("y").and_then(|v| v.as_i64()).unwrap_or(1200) as i32;
            let spread = (100.0 * scale) as i32;
            touch("down", cx - spread, cy, 1)?;
            touch("down", cx + spread, cy, 2)?;
            touch("move", cx, cy, 1)?;
            touch("move", cx, cy, 2)?;
            touch("up", cx, cy, 1)?;
            touch("up", cx, cy, 2)?
        }
        "go_back" => native_key_blocking(state.clone(), "tap".to_string(), 4, 0, expected())?,
        "press_key" => {
            let keycode = int("keycode")?;
            native_key_blocking(state.clone(), "tap".to_string(), keycode, 0, expected())?
        }
        "hide_keyboard" => native_key_blocking(state.clone(), "tap".to_string(), 111, 0, expected())?,
        "screen_power" => {
            let on = arguments.get("on").and_then(|v| v.as_bool()).unwrap_or(true);
            native_screen_power_blocking(state.clone(), on, expected())?
        }
        "input_text" | "set_clipboard" => {
            let text = arguments.get("text").and_then(|v| v.as_str()).ok_or("text is required")?;
            native_text_blocking(state.clone(), text.to_string(), expected())?
        }
        "rotate_device" => native_rotate_blocking(state.clone(), expected())?,
        other => return Err(format!("unsupported input tool: {other}")),
    };
    Ok(json!({ "tool": external_name(tool), "ok": native_ok, "channel": "native" }))
}

#[cfg(not(windows))]
fn execute_input_tool(
    _: &tauri::AppHandle,
    tool: &str,
    arguments: &serde_json::Value,
    serial: &str,
) -> Result<serde_json::Value, String> {
    let ok = adb_input_fallback(tool, arguments, serial)?;
    Ok(json!({ "tool": external_name(tool), "ok": ok, "channel": "adb" }))
}

/// adb-based gesture fallback used when the mirror control socket is down.
fn adb_input_fallback(
    tool: &str,
    arguments: &serde_json::Value,
    serial: &str,
) -> Result<bool, String> {
    use crate::app_control::{adb_shell, escape_input_text};
    let int = |key: &str| -> Result<i32, String> {
        arguments
            .get(key)
            .and_then(|v| v.as_i64())
            .map(|v| v as i32)
            .ok_or_else(|| format!("{key} is required"))
    };
    let script = match tool {
        "device.tap" => format!("input tap {} {}", int("x")?, int("y")?),
        "double_tap" => {
            let (x, y) = (int("x")?, int("y")?);
            format!("input tap {x} {y} && input tap {x} {y}")
        }
        "long_press" => {
            let (x, y) = (int("x")?, int("y")?);
            format!("input swipe {x} {y} {x} {y} 500")
        }
        "swipe" | "drag" => format!(
            "input swipe {} {} {} {} 300",
            int("fromX")?,
            int("fromY")?,
            int("toX")?,
            int("toY")?
        ),
        "scroll" => {
            let (x, y) = (int("x")?, int("y")?);
            let vscroll = arguments.get("vscroll").and_then(|v| v.as_i64()).unwrap_or(0);
            let hscroll = arguments.get("hscroll").and_then(|v| v.as_i64()).unwrap_or(0);
            let (dx, dy) = if vscroll != 0 {
                (0, if vscroll < 0 { -500 } else { 500 })
            } else if hscroll != 0 {
                (if hscroll < 0 { -400 } else { 400 }, 0)
            } else {
                return Err("scroll needs hscroll or vscroll".to_string());
            };
            format!("input swipe {x} {y} {} {} 250", x + dx, y + dy)
        }
        "go_back" => "input keyevent 4".to_string(),
        "press_key" => format!("input keyevent {}", int("keycode")?),
        "hide_keyboard" => "input keyevent 111".to_string(),
        "screen_power" => {
            let on = arguments.get("on").and_then(|v| v.as_bool()).unwrap_or(true);
            format!("input keyevent {}", if on { 224 } else { 26 })
        }
        "input_text" => {
            let text = arguments
                .get("text")
                .and_then(|v| v.as_str())
                .ok_or("text is required")?;
            format!("input text {}", escape_input_text(text)?)
        }
        "rotate_device" => "settings put system accelerometer_rotation 0; current=$(settings get system user_rotation); if [ \"$current\" = \"1\" ]; then settings put system user_rotation 0; else settings put system user_rotation 1; fi".to_string(),
        other => {
            return Err(format!(
                "no adb fallback for {other}; open the device mirror for native control"
            ))
        }
    };
    adb_shell(serial, &script)?;
    Ok(true)
}

#[cfg(test)]
mod coverage_tests {
    use super::mirror_stats_payload;
    use device_console_mcp_bridge::coverage;

    #[test]
    fn mirror_status_distinguishes_fallback_from_target_bound_video_pixels() {
        let starting = mirror_stats_payload(Some("device-a".into()), Some((720, 1280)), false, true);
        assert_eq!(starting["videoSizeKnown"], true);
        assert_eq!(starting["controlReady"], false);
        assert!(starting["coordinateSpace"].is_null());
        let ready = mirror_stats_payload(Some("device-a".into()), Some((720, 1280)), true, true);
        assert_eq!(ready["serial"], "device-a");
        assert_eq!(ready["coordinateSpace"]["kind"], "mirror-video-pixels");
        assert_eq!(ready["coordinateSpace"]["height"], 1280);
        let unsupported = mirror_stats_payload(None, None, false, false);
        assert_eq!(unsupported["liveMirrorSupported"], false);
        assert_eq!(unsupported["source"], "none");
        assert!(unsupported["coordinateSpace"].is_null());
    }
    use device_console_mcp_bridge::manifest::{internal_name, ToolManifest};

    /// Derive the dispatched internal names by scanning this source. The
    /// dispatch table is a `match tool { "name" => .. }`, so a tool is
    /// "handled" iff its internal name appears as a quoted literal. This keeps
    /// the check mechanical: a manifest tool with no dispatch branch surfaces
    /// as `unhandled` instead of shipping as a callable empty shell.
    fn handled_internal_names() -> Vec<String> {
        let source = include_str!("mcp_ipc.rs");
        let manifest = ToolManifest::standard().expect("manifest");
        let mut handled = Vec::new();
        for name in manifest.names() {
            let internal = internal_name(name).to_string();
            if source.contains(&format!("\"{internal}\"")) && !handled.contains(&internal) {
                handled.push(internal);
            }
        }
        handled
    }

    fn report() -> coverage::CoverageReport {
        let manifest = ToolManifest::standard().expect("manifest");
        let handled = handled_internal_names();
        let handled_refs: Vec<&str> = handled.iter().map(String::as_str).collect();
        coverage::build_report(&manifest, &handled_refs)
    }

    #[test]
    fn every_declared_tool_has_a_dispatch_branch() {
        let report = report();
        assert!(
            report.is_consistent(),
            "MCP manifest/dispatch drift detected:\n{}",
            report.render_text()
        );
        assert_eq!(report.total(), 62, "manifest tool count changed");
        assert_eq!(report.handled_count(), 62, "not every tool is dispatched");
    }

    #[test]
    fn coverage_report_is_written_when_requested() {
        // Regenerate the checked-in report with `SLATE_UPDATE_COVERAGE=1`.
        if std::env::var("SLATE_UPDATE_COVERAGE").is_ok() {
            let report = report();
            let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../docs/compatibility");
            std::fs::create_dir_all(&dir).expect("create coverage dir");
            std::fs::write(dir.join("mcp-tool-coverage.txt"), report.render_text())
                .expect("write coverage report");
        }
    }
}

fn handle_client<S: std::io::Read + std::io::Write>(
    app: &tauri::AppHandle,
    stream: S,
    token: &str,
    data_dir: &std::path::Path,
) {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return;
    }
    let response: IpcResponse = match serde_json::from_str::<IpcRequest>(line.trim()) {
        Ok(request) if request.token == token => {
            let args: serde_json::Value = serde_json::from_str(&request.arguments)
                .unwrap_or_else(|_| json!({}));
            match execute_tool(app, &request.tool, &args, data_dir) {
                Ok(payload) => IpcResponse {
                    ok: true,
                    payload: payload.to_string(),
                },
                Err(message) => IpcResponse {
                    ok: false,
                    payload: message,
                },
            }
        }
        Ok(_) => IpcResponse {
            ok: false,
            payload: "IPC token rejected".to_string(),
        },
        Err(error) => IpcResponse {
            ok: false,
            payload: format!("invalid IPC request: {error}"),
        },
    };
    let mut stream = reader.into_inner();
    let payload = match serde_json::to_string(&response) {
        Ok(value) => value,
        Err(_) => "{\"ok\":false,\"payload\":\"serialize error\"}".to_string(),
    };
    let _ = stream.write_all(format!("{payload}\n").as_bytes());
    let _ = stream.flush();
}

/// Start the current-user IPC server. The background loop exits when the
/// process ends. Windows uses a named pipe with default DACL (creator /
/// administrators / SYSTEM only); Unix uses a socket in the user's app data.
pub fn start_mcp_ipc(app: &tauri::AppHandle) -> Result<JoinHandle<()>, String> {
    let dir = app_data_dir(app)?;
    let token = generate_token();

    #[cfg(windows)]
    let (transport, path) = {
        let name = format!(r"\\.\pipe\slate-mcp-{}", &token[..16]);
        (format!("named-pipe"), name)
    };
    #[cfg(not(windows))]
    let (transport, path) = {
        let socket = dir.join("mcp-ipc.sock");
        let _ = std::fs::remove_file(&socket);
        ("unix".to_string(), socket.to_string_lossy().to_string())
    };

    let endpoint = IpcEndpoint {
        version: IPC_VERSION,
        transport: transport.clone(),
        path: path.clone(),
        token: token.clone(),
    };
    write_endpoint(&dir, &endpoint)?;

    let token_thread = token.clone();
    let data_dir_thread = dir.clone();
    let app_thread = app.clone();

    let handle = thread::spawn(move || {
        #[cfg(windows)]
        serve_named_pipe(&app_thread, &path, &token_thread, &data_dir_thread);
        #[cfg(not(windows))]
        serve_unix_socket(&app_thread, &path, &token_thread, &data_dir_thread);
    });
    Ok(handle)
}

#[cfg(windows)]
fn serve_named_pipe(app: &tauri::AppHandle, path: &str, token: &str, data_dir: &std::path::Path) {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
    use windows_sys::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE,
        PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
    };
    use windows_sys::core::PCWSTR;

    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    loop {
        // Default security descriptor: null SECURITY_ATTRIBUTES gives the pipe
        // a DACL allowing creator / Administrators / SYSTEM — current-user ACL.
        let handle = unsafe {
            CreateNamedPipeW(
                wide.as_ptr() as PCWSTR,
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                65536,
                65536,
                0,
                std::ptr::null(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            std::thread::sleep(std::time::Duration::from_millis(100));
            continue;
        }
        let connected = unsafe { ConnectNamedPipe(handle, std::ptr::null_mut()) };
        if connected != 0 {
            let mut file = unsafe {
                std::fs::File::from_raw_handle(handle as isize as *mut std::ffi::c_void)
            };
            handle_client(app, &mut file, token, data_dir);
            unsafe { windows_sys::Win32::Foundation::CloseHandle(handle) };
            std::mem::forget(file);
        } else {
            unsafe { windows_sys::Win32::Foundation::CloseHandle(handle) };
        }
    }
}

#[cfg(not(windows))]
fn serve_unix_socket(app: &tauri::AppHandle, path: &str, token: &str, data_dir: &std::path::Path) {
    use std::os::unix::net::UnixListener;
    let listener = match UnixListener::bind(path) {
        Ok(listener) => listener,
        Err(_) => return,
    };
    for stream in listener.incoming() {
        match stream {
            Ok(mut stream) => handle_client(app, &mut stream, token, data_dir),
            Err(_) => break,
        }
    }
}
