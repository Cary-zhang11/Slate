//! Current-user IPC server for the MCP bridge.
//!
//! Windows named pipe (default DACL = creator / Administrators / SYSTEM) or
//! macOS Unix socket in the current-user app data directory, plus a random
//! token in the handshake file. Tool dispatch applies the desktop approval
//! policy to risky tools and the native writer's ownership rules to input.

use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};

use device_console_mcp_bridge::ipc::{
    generate_token, read_endpoint, write_endpoint, IpcEndpoint, IpcRequest, IpcResponse, IPC_VERSION,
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
use crate::video_profile::{effective_video_profile, VideoProfile};
#[cfg(windows)]
use crate::video_surface::{native_input, NativeSurfaceState};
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
const MCP_DISABLED: &str = "MCP is disabled in Device Console (toggle it in the MCP pane)";
const SELF_TEST_TOOL: &str = "__slate_desktop_self_test";
const SELF_TEST_ACK: &str = "\"slate-ipc-ok\"";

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
        return Err(MCP_DISABLED.to_string());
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
            let before = probe_display(&chosen).ok();
            // The PNG comes from Android screencap, not the live (possibly
            // resized) mirror. Don't retry the same ADB command under a new path.
            let view = capture_screenshot_to(data_dir, &chosen)?;
            let coordinate_space = before
                .filter(|geometry| geometry.size == (view.width, view.height))
                .filter(|geometry| probe_display(&chosen).as_ref().is_ok_and(|after| after == geometry))
                .map(|geometry| json!({
                    "kind": "device-display-pixels", "origin": "top-left", "serial": chosen,
                    "width": view.width, "height": view.height,
                    "displayUniqueId": geometry.unique_id, "rotation": geometry.rotation
                }));
            Ok(json!({
                "path": view.path,
                "serial": chosen,
                "width": view.width,
                "height": view.height,
                "bytes": view.bytes,
                "channel": "adb",
                "coordinateSpace": coordinate_space,
                "note": "A null coordinateSpace means default-display geometry could not be verified. Use current mirror stats for input instead."
            }))
        }
        "get_mirror_stats" => {
            let target = serial().ok();
            #[cfg(windows)]
            let (size, control_ready, token, active_profile) = target.as_deref()
                .map(|serial| crate::video_surface::native_mirror_dimensions(&app.state::<NativeSurfaceState>(), serial))
                .unwrap_or((None, false, None, None));
            #[cfg(not(windows))]
            let (size, control_ready, token, active_profile) = (None, false, None::<String>, None);
            let profile = active_profile
                .unwrap_or_else(|| effective_video_profile(app, target.as_deref()));
            Ok(mirror_stats_payload(target, size, control_ready, token.as_deref(), cfg!(windows), profile, active_profile.is_some()))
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
            // Exact matching key for policy only; never log or return it to the WebView.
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
    token: Option<&str>,
    live_supported: bool,
    profile: VideoProfile,
    profile_active: bool,
) -> serde_json::Value {
    json!({
        "serial": target,
        "source": if size.is_some() { "scrcpy" } else { "none" },
        "liveMirrorSupported": live_supported,
        "videoSizeKnown": size.is_some(),
        "controlReady": control_ready,
        "coordinateSpace": target.as_ref().zip(token).zip(size)
            .filter(|(_, size)| control_ready && valid_size(*size))
            .map(|((serial, session_token), (width, height))| json!({
                "kind": "mirror-video-pixels", "origin": "top-left", "serial": serial,
                "width": width, "height": height, "sessionToken": session_token
            })),
        "maxSize": profile.max_size.to_string(),
        "bitRate": profile.bit_rate.to_string(),
        "maxFps": profile.max_fps.to_string(),
        "profileSource": if profile_active { "active-session" } else { "next-session" },
        "note": "Copy coordinateSpace with mirror points. Refresh after rotation, a video encoder restart or switching devices. Untagged inputs use live video pixels with native control, otherwise device pixels for supported ADB actions. Encoder limits are configuration, not measured FPS/resolution."
    })
}

type Size = (u32, u32);
type Point = (i32, i32);

fn fits_full_display((sw, sh): Size, (tw, th): Size) -> bool {
    if !valid_size((tw, th)) || tw > sw || th > sh {
        return false;
    }
    let error = (u64::from(sw) * u64::from(th)).abs_diff(u64::from(sh) * u64::from(tw));
    if error == 0 {
        return true;
    }
    // Slate requests the whole default screen, without crop/orientation
    // overrides. scrcpy v5 constrains each encoded axis to codec alignment.
    // Allow up to four encoded pixels of rounding on the short axis only;
    // reject a transposition or any meaningful aspect deviation.
    sw.cmp(&sh) == tw.cmp(&th)
        && tw.max(th) >= 320
        && error <= 4 * u64::from(sw.max(sh))
}

#[derive(Debug, PartialEq, Eq)]
struct DisplayGeometry {
    unique_id: String,
    size: Size,
    rotation: u8,
}

fn valid_size((w, h): Size) -> bool {
    (1..=u16::MAX as u32).contains(&w) && (1..=u16::MAX as u32).contains(&h)
}

/// screencap without -d and this full-screen scrcpy stream may otherwise refer
/// to different displays. Require exactly one SurfaceFlinger physical display
/// and match it to WindowManager's current geometry for logical display 0.
fn parse_display_probe(output: &str) -> Option<DisplayGeometry> {
    let (physical, logical) = output.split_once("\n--slate-logical-display--\n")?;
    let mut physical = physical.lines().filter(|line| !line.trim().is_empty());
    let physical_id: u64 = physical.next()?.trim().strip_prefix("Display ")?
        .split_whitespace().next()?.parse().ok()?;
    if physical.next().is_some() {
        return None;
    }
    let unique_id = format!("local:{physical_id}");
    let mut default = logical.lines().map(str::trim).filter_map(|line| {
        let info = line.strip_prefix("mOverrideDisplayInfo=DisplayInfo{")?;
        let (_, id) = info.split_once("\", displayId ")?;
        id.starts_with("0,").then_some(info)
    });
    let info = default.next()?;
    if default.next().is_some() {
        return None;
    }
    let reported_id = info.split_once(", uniqueId \"")?.1.split_once('"')?.0;
    if reported_id != unique_id {
        return None;
    }
    let dims = info.split_once(", real ")?.1.split_once(',')?.0;
    let (w, h) = dims.split_once(" x ")?;
    let size = (w.parse().ok()?, h.parse().ok()?);
    let rotation = info.split_once(", rotation ")?.1.split_once(',')?.0.parse().ok()?;
    (valid_size(size) && rotation <= 3).then_some(DisplayGeometry { unique_id, size, rotation })
}

fn probe_display(serial: &str) -> Result<DisplayGeometry, String> {
    let output = crate::app_control::adb_shell(
        serial,
        "dumpsys SurfaceFlinger --display-id && echo --slate-logical-display-- && dumpsys display",
    )?;
    parse_display_probe(&output).ok_or_else(|| "cannot verify default display identity, size and rotation".into())
}

#[derive(serde::Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
enum CoordinateOrigin {
    #[default]
    TopLeft,
}

#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", rename_all_fields = "camelCase", deny_unknown_fields)]
enum CoordinateSpace {
    DeviceDisplayPixels {
        serial: String,
        width: u32,
        height: u32,
        #[serde(default, rename = "origin")]
        _origin: CoordinateOrigin,
        display_unique_id: String,
        rotation: u8,
    },
    MirrorVideoPixels {
        serial: String,
        width: u32,
        height: u32,
        #[serde(default, rename = "origin")]
        _origin: CoordinateOrigin,
        session_token: String,
    },
}

fn parse_coordinate_space(tool: &str, arguments: &serde_json::Value) -> Result<Option<CoordinateSpace>, String> {
    let Some(space) = arguments.get("coordinateSpace") else { return Ok(None) };
    if !matches!(tool, "device.tap" | "double_tap" | "long_press" | "swipe" | "drag" | "pinch" | "scroll") {
        return Err("coordinateSpace is only supported for coordinate input tools".into());
    }
    serde_json::from_value(space.clone())
        .map(Some)
        .map_err(|error| format!("invalid coordinateSpace: {error}"))
}

#[derive(Clone, Copy)]
struct CoordinateMap {
    source: Size,
    target: Size,
}

impl CoordinateMap {
    fn point(self, (x, y): Point) -> Result<Point, String> {
        let (sw, sh) = self.source;
        let (tw, th) = self.target;
        if x < 0 || y < 0 || x as u32 >= sw || y as u32 >= sh {
            return Err("point is outside its coordinateSpace".into());
        }
        Ok(((i64::from(x) * i64::from(tw) / i64::from(sw)) as i32,
            (i64::from(y) * i64::from(th) / i64::from(sh)) as i32))
    }
}

fn coordinate_map(
    space: Option<&CoordinateSpace>,
    serial: &str,
    mirror: Option<(Option<Size>, &str)>,
    display: impl FnOnce() -> Result<DisplayGeometry, String>,
) -> Result<Option<CoordinateMap>, String> {
    let Some(space) = space else { return Ok(None) };
    let (bound_serial, source) = match space {
        CoordinateSpace::DeviceDisplayPixels { serial, width, height, .. }
        | CoordinateSpace::MirrorVideoPixels { serial, width, height, .. } => (serial, (*width, *height)),
    };
    if bound_serial != serial || !valid_size(source) {
        return Err("coordinateSpace does not match the target serial or has invalid dimensions".into());
    }
    let target = match space {
        CoordinateSpace::MirrorVideoPixels { session_token, .. } => {
            if !session_token.is_empty() && mirror == Some((Some(source), session_token.as_str())) {
                source
            } else {
                return Err("stale or unavailable mirror coordinateSpace; refresh slate_get_mirror_stats (not sent via ADB)".into());
            }
        }
        CoordinateSpace::DeviceDisplayPixels { display_unique_id, rotation, .. } => {
            let current = display()?;
            if current.unique_id != *display_unique_id || current.rotation != *rotation || current.size != source {
                return Err("screenshot display identity, size or rotation changed; take a fresh screenshot".into());
            }
            let target = match mirror {
                None => source,
                Some((size, _)) => size.ok_or("mirror video size is not available")?,
            };
            if !fits_full_display(source, target) {
                return Err("cannot verify screenshot-to-mirror scale; use slate_get_mirror_stats coordinates".into());
            }
            target
        }
    };
    Ok(Some(CoordinateMap { source, target }))
}

fn optional_int(arguments: &serde_json::Value, key: &str) -> Result<Option<i32>, String> {
    arguments.get(key).map(|value| {
        value.as_i64().and_then(|n| i32::try_from(n).ok())
            .ok_or_else(|| format!("{key} must be a 32-bit integer"))
    }).transpose()
}

fn input_int(arguments: &serde_json::Value, key: &str) -> Result<i32, String> {
    optional_int(arguments, key)?.ok_or_else(|| format!("{key} is required"))
}

fn input_point(
    arguments: &serde_json::Value, x: &str, y: &str, map: Option<CoordinateMap>,
) -> Result<Point, String> {
    let point = (input_int(arguments, x)?, input_int(arguments, y)?);
    map.map_or(Ok(point), |map| map.point(point))
}

#[cfg(windows)]
fn pinch_geometry(
    arguments: &serde_json::Value,
    size: Size,
    map: Option<CoordinateMap>,
) -> Result<(Point, i32, i32), String> {
    let scale = arguments.get("scale").and_then(|value| value.as_f64())
        .filter(|scale| scale.is_finite() && *scale > 0.0)
        .ok_or("scale must be a positive finite number")?;
    if !valid_size(size) || size.0 < 5 {
        return Err("target is too narrow for two distinct moving touches".into());
    }
    let source = map.map_or(size, |map| map.source);
    let raw = (
        optional_int(arguments, "x")?.unwrap_or((source.0 / 2) as i32),
        optional_int(arguments, "y")?.unwrap_or((source.1 / 2) as i32),
    );
    let (x, y) = map.map_or(Ok(raw), |map| map.point(raw))?;
    // Keep room on each side, including when the requested center is on
    // an edge. Both fingers remain distinct throughout the gesture.
    let cx = x.clamp(2, size.0 as i32 - 3);
    let cy = y.clamp(0, size.1 as i32 - 1);
    let radius = ((size.0.min(size.1) / 8) as i32)
        .max(2)
        .min(cx)
        .min(size.0 as i32 - 1 - cx);
    let smaller = |value: f64| (value.round() as i32).clamp(1, radius);
    let (start, end) = if scale >= 1.0 {
        (smaller(f64::from(radius) / scale), radius)
    } else {
        (radius, smaller(f64::from(radius) * scale))
    };
    Ok(((cx, cy), start, end))
}

#[cfg(windows)]
fn write_pinch(
    (cx, cy): Point,
    start: i32,
    end: i32,
    mut touch: impl FnMut(&str, Point, i64) -> Result<(), String>,
    mut pause: impl FnMut(u64),
) -> Result<(), String> {
    let mut pair = |action, radius| {
        touch(action, (cx - radius, cy), 1)?;
        touch(action, (cx + radius, cy), 2)
    };
    pair("down", start)?;
    for step in 1..=10 {
        pause(12);
        pair("move", start + (end - start) * step / 10)?;
    }
    pair("up", end)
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
    let space = parse_coordinate_space(tool, arguments)?;
    let native = native_input(&state, serial);
    let snapshot = native.as_ref().map(|input| (input.size(), input.token()));
    let map = coordinate_map(space.as_ref(), serial, snapshot, || probe_display(serial))?;
    let Some(input) = native.as_ref() else {
        return execute_adb_input(tool, arguments, serial, map);
    };
    // Native was selected once. Busy, cancellation and write errors never
    // replay input through ADB (the remote outcome may be unknown).
    let size = || snapshot.and_then(|(size, _)| size).filter(|size| valid_size(*size))
        .ok_or_else(|| "native mirror video size is not available".to_string());
    let point = |x, y| input_point(arguments, x, y, map);
    let pause = |ms| std::thread::sleep(std::time::Duration::from_millis(ms));
    let native_ok = match tool {
        "device.tap" | "double_tap" | "long_press" => {
            let position = point("x", "y")?;
            let count = if tool == "double_tap" { 2 } else { 1 };
            let hold = tool == "long_press";
            let gesture = input.gesture(size()?)?;
            for i in 0..count {
                gesture.touch("down", position, 1)?;
                if hold {
                    pause(500);
                }
                gesture.touch("up", position, 1)?;
                if i + 1 < count {
                    pause(80);
                }
            }
            true
        }
        "swipe" | "drag" => {
            let (from, to) = (point("fromX", "fromY")?, point("toX", "toY")?);
            let gesture = input.gesture(size()?)?;
            gesture.touch("down", from, 1)?;
            let steps = 10;
            for step in 1..=steps {
                let lerp = |a: i32, b: i32| (i64::from(a) + (i64::from(b) - i64::from(a)) * step / steps) as i32;
                gesture.touch("move", (lerp(from.0, to.0), lerp(from.1, to.1)), 1)?;
                pause(12);
            }
            gesture.touch("up", to, 1)?;
            true
        }
        "scroll" => {
            let delta = (
                optional_int(arguments, "hscroll")?.unwrap_or(0),
                optional_int(arguments, "vscroll")?.unwrap_or(0),
            );
            input.scroll(point("x", "y")?, delta, size()?)?
        }
        "pinch" => {
            let size = size()?;
            let (center, start, end) = pinch_geometry(arguments, size, map)?;
            let gesture = input.gesture(size)?;
            write_pinch(center, start, end, |action, point, id| gesture.touch(action, point, id), pause)?;
            true
        }
        "go_back" => input.key(4)?,
        "press_key" => input.key(input_int(arguments, "keycode")?)?,
        "hide_keyboard" => input.key(111)?,
        "screen_power" => {
            let on = arguments.get("on").and_then(|v| v.as_bool()).unwrap_or(true);
            input.screen_power(on)?
        }
        "input_text" | "set_clipboard" => {
            let text = arguments.get("text").and_then(|v| v.as_str()).ok_or("text is required")?;
            input.text(text)?
        }
        "rotate_device" => input.rotate()?,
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
    let space = parse_coordinate_space(tool, arguments)?;
    let map = coordinate_map(space.as_ref(), serial, None, || probe_display(serial))?;
    execute_adb_input(tool, arguments, serial, map)
}

fn execute_adb_input(
    tool: &str, arguments: &serde_json::Value, serial: &str, map: Option<CoordinateMap>,
) -> Result<serde_json::Value, String> {
    let ok = adb_input_fallback(tool, arguments, serial, map)?;
    Ok(json!({ "tool": external_name(tool), "ok": ok, "channel": "adb" }))
}

/// adb-based gesture fallback used when the mirror control socket is down.
fn adb_input_fallback(
    tool: &str,
    arguments: &serde_json::Value,
    serial: &str,
    map: Option<CoordinateMap>,
) -> Result<bool, String> {
    use crate::app_control::{adb_shell, escape_input_text};
    let point = |x, y| input_point(arguments, x, y, map);
    let script = match tool {
        "device.tap" => {
            let (x, y) = point("x", "y")?;
            format!("input tap {x} {y}")
        }
        "double_tap" => {
            let (x, y) = point("x", "y")?;
            format!("input tap {x} {y} && input tap {x} {y}")
        }
        "long_press" => {
            let (x, y) = point("x", "y")?;
            format!("input swipe {x} {y} {x} {y} 500")
        }
        "swipe" | "drag" => {
            let ((x1, y1), (x2, y2)) = (point("fromX", "fromY")?, point("toX", "toY")?);
            format!("input swipe {x1} {y1} {x2} {y2} 300")
        }
        "scroll" => {
            let (x, y) = point("x", "y")?;
            let vscroll = optional_int(arguments, "vscroll")?.unwrap_or(0);
            let hscroll = optional_int(arguments, "hscroll")?.unwrap_or(0);
            let (dx, dy) = if vscroll != 0 {
                (0, if vscroll < 0 { -500 } else { 500 })
            } else if hscroll != 0 {
                (if hscroll < 0 { -400 } else { 400 }, 0)
            } else {
                return Err("scroll needs hscroll or vscroll".to_string());
            };
            let (mut end_x, mut end_y) = (x.saturating_add(dx), y.saturating_add(dy));
            if let Some(map) = map {
                end_x = end_x.clamp(0, map.target.0 as i32 - 1);
                end_y = end_y.clamp(0, map.target.1 as i32 - 1);
            }
            format!("input swipe {x} {y} {end_x} {end_y} 250")
        }
        "go_back" => "input keyevent 4".to_string(),
        "press_key" => format!("input keyevent {}", input_int(arguments, "keycode")?),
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
    use crate::video_profile::VideoProfile;
    use device_console_mcp_bridge::coverage;

    #[test]
    fn mirror_status_distinguishes_fallback_from_target_bound_video_pixels() {
        let profile = VideoProfile { max_size: 1600, ..VideoProfile::default() };
        let starting = mirror_stats_payload(Some("device-a".into()), Some((720, 1280)), false, None, true, profile, true);
        assert_eq!(starting["videoSizeKnown"], true);
        assert_eq!(starting["controlReady"], false);
        assert!(starting["coordinateSpace"].is_null());
        let ready = mirror_stats_payload(Some("device-a".into()), Some((720, 1280)), true, Some("token-a"), true, profile, true);
        assert_eq!(ready["serial"], "device-a");
        assert_eq!(ready["coordinateSpace"]["kind"], "mirror-video-pixels");
        assert_eq!(ready["coordinateSpace"]["height"], 1280);
        assert_eq!(ready["coordinateSpace"]["serial"], "device-a");
        assert_eq!(ready["coordinateSpace"]["sessionToken"], "token-a");
        assert_eq!(ready["maxSize"], "1600");
        assert_eq!(ready["maxFps"], "90");
        assert_eq!(ready["bitRate"], "16000000");
        assert_eq!(ready["profileSource"], "active-session");
        let unsupported = mirror_stats_payload(None, None, false, None, false, VideoProfile::default(), false);
        assert_eq!(unsupported["liveMirrorSupported"], false);
        assert_eq!(unsupported["source"], "none");
        assert!(unsupported["coordinateSpace"].is_null());
        assert_eq!(unsupported["profileSource"], "next-session");
    }

    const DISPLAY_DUMP: &str = concat!(
        "Display 123 (HWC display 0): port=0 pnpId=ABC\n",
        "--slate-logical-display--\n  Logical Displays: size=2\n",
        "  mBaseDisplayInfo=DisplayInfo{\"Built-in Screen\", displayId 0, real 800 x 400, rotation 0, uniqueId \"local:123\"}\n",
        "  mOverrideDisplayInfo=DisplayInfo{\"Built-in Screen\", displayId 0, real 400 x 800, rotation 1, uniqueId \"local:123\"}\n",
        "  mOverrideDisplayInfo=DisplayInfo{\"scrcpy\", displayId 7, real 200 x 400, rotation 0, uniqueId \"virtual:scrcpy\"}\n",
    );

    #[test]
    fn screenshot_space_maps_verified_pixels_and_refuses_unknown_geometry() {
        use super::*;
        let args = json!({
            "x": 399, "y": 799,
            "coordinateSpace": {
                "kind": "device-display-pixels", "origin": "top-left", "serial": "device-a",
                "width": 400, "height": 800, "displayUniqueId": "local:123", "rotation": 1
            }
        });
        let space = parse_coordinate_space("device.tap", &args).unwrap();
        let probe = || parse_display_probe(DISPLAY_DUMP).ok_or_else(|| "unknown display".into());
        let map = coordinate_map(space.as_ref(), "device-a", Some((Some((200, 400)), "token")), probe)
            .unwrap();
        assert_eq!(input_point(&args, "x", "y", map).unwrap(), (199, 399));
        assert!(map.unwrap().point((400, 799)).is_err());
        assert!(map.unwrap().point((-1, 0)).is_err());
        let adb = coordinate_map(space.as_ref(), "device-a", None, probe).unwrap();
        assert_eq!(input_point(&args, "x", "y", adb).unwrap(), (399, 799));
        for wrong_size in [(400, 200), (220, 400), (800, 1600)] {
            assert!(coordinate_map(space.as_ref(), "device-a", Some((Some(wrong_size), "token")), probe).is_err());
        }
        let rotated = || Ok(DisplayGeometry { rotation: 3, ..probe().unwrap() });
        assert!(coordinate_map(space.as_ref(), "device-a", None, rotated).is_err());
        assert!(coordinate_map(space.as_ref(), "device-b", None, || panic!("different serial must not probe")).is_err());
        assert!(parse_display_probe(&format!("Display 456 (HWC display 1): port=1\n{DISPLAY_DUMP}")).is_none());
        assert!(parse_display_probe(&DISPLAY_DUMP.replace("local:123", "local:456")).is_none());
        assert!(parse_display_probe(&DISPLAY_DUMP.replace("mOverrideDisplayInfo", "mBaseDisplayInfo")).is_none());
    }

    #[test]
    fn verified_default_display_allows_only_small_video_encoder_alignment() {
        use super::*;
        let space = CoordinateSpace::DeviceDisplayPixels {
            serial: "device-a".into(), width: 1080, height: 2340,
            _origin: CoordinateOrigin::TopLeft, display_unique_id: "local:123".into(), rotation: 0,
        };
        let probe = || Ok(DisplayGeometry { unique_id: "local:123".into(), size: (1080, 2340), rotation: 0 });
        let aligned = coordinate_map(Some(&space), "device-a", Some((Some((592, 1280)), "token")), probe)
            .unwrap().unwrap();
        assert_eq!(aligned.point((540, 1170)).unwrap(), (296, 640));
        assert!(coordinate_map(Some(&space), "device-a", Some((Some((605, 1280)), "token")), probe).is_err());
    }

    #[test]
    fn explicit_mirror_space_never_downgrades_to_adb() {
        use super::*;
        let args = json!({ "coordinateSpace": {
            "kind": "mirror-video-pixels", "serial": "device-a",
            "width": 720, "height": 1280, "sessionToken": "current"
        }});
        let space = parse_coordinate_space("swipe", &args).unwrap();
        let check = |mirror| coordinate_map(space.as_ref(), "device-a", mirror, || panic!("mirror space never probes ADB"));
        assert!(check(Some((Some((720, 1280)), "current"))).unwrap().is_some());
        for wrong in [None, Some((None, "current")), Some((Some((720, 1280)), "old")),
                      Some((Some((1280, 720)), "current"))] {
            assert!(check(wrong).is_err());
        }
        assert!(parse_coordinate_space("device.tap", &json!({"coordinateSpace": null})).is_err());
        assert!(parse_coordinate_space("press_key", &args).is_err());
        assert!(coordinate_map(None, "device-a", None, || panic!("legacy space does not probe")).unwrap().is_none());
        assert!(input_point(&json!({"x": 4294967296i64, "y": 1}), "x", "y", None).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn pinch_uses_the_target_center_and_keeps_both_fingers_in_bounds() {
        use super::*;
        let (center, start, end) = pinch_geometry(&json!({"scale": 2.0}), (320, 640), None).unwrap();
        assert_eq!(center, (160, 320));
        assert_eq!(end, start * 2);
        let (center, start, end) = pinch_geometry(
            &json!({"scale": 0.1, "x": 319, "y": 639}), (320, 640), None,
        ).unwrap();
        assert!(start > end && end >= 1);
        assert!(center.0 + start < 320);
        assert_eq!(center.1, 639);
        assert!(pinch_geometry(&json!({"scale": 0}), (320, 640), None).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn pinch_tool_writes_two_downs_paired_moves_then_two_ups() {
        let mut events = Vec::new();
        super::write_pinch((10, 20), 2, 5, |action, point, id| {
            events.push((action.to_string(), point, id));
            Ok(())
        }, |_| {}).unwrap();
        assert_eq!(events.len(), 24);
        let edge = |i: usize, action, point, id| {
            assert_eq!((events[i].0.as_str(), events[i].1, events[i].2), (action, point, id));
        };
        edge(0, "down", (8, 20), 1);
        edge(1, "down", (12, 20), 2);
        for pair in events[2..22].chunks_exact(2) {
            assert!(pair.iter().all(|event| event.0 == "move"));
            assert_eq!((pair[0].2, pair[1].2), (1, 2));
            assert!(pair[0].1.0 < pair[1].1.0);
        }
        edge(22, "up", (5, 20), 1);
        edge(23, "up", (15, 20), 2);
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

#[derive(Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
enum IpcCheck {
    Passed,
    Disabled,
    Failed,
}

#[derive(Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
enum ScreenshotCheck {
    Passed,
    Failed,
    NoTarget,
    Skipped,
}

#[derive(serde::Serialize)]
pub struct McpSelfTest {
    ipc: IpcCheck,
    screenshot: ScreenshotCheck,
}

async fn run_self_test<Probe: std::future::Future<Output = bool>>(
    target: Option<&str>,
    ipc: IpcCheck,
    check_screenshot: impl FnOnce(String) -> Probe,
) -> McpSelfTest {
    let screenshot = match (ipc == IpcCheck::Passed, target.filter(|s| !s.trim().is_empty())) {
        (false, _) => ScreenshotCheck::Skipped,
        (true, None) => ScreenshotCheck::NoTarget,
        (true, Some(target)) => {
            if check_screenshot(target.to_string()).await { ScreenshotCheck::Passed }
            else { ScreenshotCheck::Failed }
        }
    };
    McpSelfTest { ipc, screenshot }
}

async fn self_test_ipc(dir: &std::path::Path) -> Result<IpcResponse, String> {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    let dir = dir.to_path_buf();
    let IpcEndpoint { path, token, .. } = tauri::async_runtime::spawn_blocking(move || read_endpoint(&dir))
        .await.map_err(|error| error.to_string())??;
    #[cfg(windows)]
    let mut stream = tokio::net::windows::named_pipe::ClientOptions::new()
        .open(path).map_err(|e| e.to_string())?;
    #[cfg(not(windows))]
    let mut stream = tokio::net::UnixStream::connect(path).await.map_err(|e| e.to_string())?;
    let mut line = serde_json::to_vec(&IpcRequest {
        token, tool: SELF_TEST_TOOL.into(), arguments: "{}".into(),
    }).map_err(|e| e.to_string())?;
    line.push(b'\n');
    stream.write_all(&line).await.map_err(|e| e.to_string())?;
    line.clear();
    BufReader::new(stream.take(4096)).read_until(b'\n', &mut line).await.map_err(|e| e.to_string())?;
    if line.last() != Some(&b'\n') {
        return Err("missing IPC response line".into());
    }
    serde_json::from_slice(&line).map_err(|e| e.to_string())
}

async fn self_test_screenshot(target: String, deadline: tokio::time::Instant) -> bool {
    use std::process::Stdio;
    use tokio::io::AsyncReadExt;
    use crate::screenshot::{validate_png, MAX_PNG_BYTES};
    if tokio::time::Instant::now() >= deadline {
        return false;
    }
    let mut command = crate::app_control::adb_command();
    command.args(["-s", &target, "exec-out", "screencap", "-p"])
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let Ok(mut child) = tokio::process::Command::from(command).kill_on_drop(true).spawn() else { return false };
    let output = tokio::time::timeout_at(deadline, async {
        let mut bytes = Vec::new();
        child.stdout.take()?.take(MAX_PNG_BYTES as u64 + 1).read_to_end(&mut bytes).await.ok()?;
        if bytes.len() > MAX_PNG_BYTES || !child.wait().await.ok()?.success() {
            return None;
        }
        Some(bytes)
    }).await;
    let Ok(Some(bytes)) = output else {
        // Kill only the child owned by this probe; never touch the ADB server.
        let _ = child.kill().await;
        let _ = child.wait().await;
        return false;
    };
    let check = tauri::async_runtime::spawn_blocking(move || validate_png(&bytes).is_some());
    matches!(tokio::time::timeout_at(deadline, check).await, Ok(Ok(true)))
}

/// Check the installed app's real IPC endpoint using the bridge's client
/// protocol. The optional target read stays in memory; no artifact, clipboard,
/// device selection, input, or approval is changed by this command.
#[tauri::command]
pub async fn device_console_mcp_self_test(
    app: tauri::AppHandle,
    serial: Option<String>,
) -> Result<McpSelfTest, &'static str> {
    use std::time::Duration;
    static RUNNING: AtomicBool = AtomicBool::new(false);
    const TIMEOUT: Duration = Duration::from_secs(8);

    let dir = app_data_dir(&app).map_err(|_| "ipc directory unavailable")?;
    if RUNNING.swap(true, Ordering::AcqRel) {
        return Err("self-test already running");
    }
    struct ResetOnExit;
    impl Drop for ResetOnExit {
        fn drop(&mut self) {
            RUNNING.store(false, Ordering::Release);
        }
    }
    let _reset = ResetOnExit;
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    let ipc = match tokio::time::timeout_at(deadline, self_test_ipc(&dir)).await {
        Ok(Ok(response)) if response.ok && response.payload == SELF_TEST_ACK => IpcCheck::Passed,
        Ok(Ok(response)) if !response.ok && response.payload == MCP_DISABLED => IpcCheck::Disabled,
        _ => IpcCheck::Failed,
    };
    Ok(run_self_test(serial.as_deref(), ipc, |target| self_test_screenshot(target, deadline)).await)
}

fn handle_ipc_request(
    line: &str,
    token: &str,
    enabled: bool,
    dispatch: impl FnOnce(&str, &serde_json::Value) -> Result<serde_json::Value, String>,
) -> IpcResponse {
    let response = match serde_json::from_str::<IpcRequest>(line.trim()) {
        Ok(request) if request.token != token => Err("IPC token rejected".to_string()),
        Ok(request) if request.tool == SELF_TEST_TOOL => {
            if enabled { Ok(SELF_TEST_ACK.to_string()) } else { Err(MCP_DISABLED.to_string()) }
        }
        Ok(request) => {
            let args = serde_json::from_str(&request.arguments).unwrap_or_else(|_| json!({}));
            dispatch(&request.tool, &args).map(|payload| payload.to_string())
        }
        Err(error) => Err(format!("invalid IPC request: {error}")),
    };
    match response {
        Ok(payload) => IpcResponse { ok: true, payload },
        Err(payload) => IpcResponse { ok: false, payload },
    }
}

#[cfg(test)]
mod mcp_self_test_tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn mcp_probe_uses_local_pipe_and_can_timeout_then_retry() {
        use std::time::Duration;
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
        use tokio::net::windows::named_pipe::ServerOptions;
        use tokio::time::timeout;

        let token = generate_token();
        let dir = std::env::temp_dir().join(format!("slate-self-test-{token}"));
        let path = format!(r"\\.\pipe\slate-self-test-{token}");
        write_endpoint(&dir, &IpcEndpoint {
            version: IPC_VERSION, transport: "named-pipe".to_string(), path: path.clone(), token: token.clone(),
        }).unwrap();
        tauri::async_runtime::block_on(async {
            let stalled = ServerOptions::new().create(&path).unwrap();
            let result = timeout(Duration::from_millis(100), self_test_ipc(&dir)).await;
            assert!(result.is_err());
            // Cancellation closed the blocked client. A fresh server can
            // serve the next probe using the same endpoint and token.
            let _ = stalled.disconnect();
            drop(stalled);
            let server = ServerOptions::new().create(&path).unwrap();
            let responder = tauri::async_runtime::spawn(async move {
                server.connect().await.unwrap();
                let mut stream = tokio::io::BufReader::new(server);
                let mut line = String::new();
                stream.read_line(&mut line).await.unwrap();
                let reply = handle_ipc_request(&line, &token, true, |_, _| panic!("probe was dispatched"));
                let reply = format!("{}\n", serde_json::to_string(&reply).unwrap());
                stream.get_mut().write_all(reply.as_bytes()).await.unwrap();
                // Keep the endpoint open until the client reads its reply.
                line.clear();
                stream.read_line(&mut line).await.unwrap();
            });
            let response = timeout(Duration::from_secs(3), self_test_ipc(&dir)).await.unwrap().unwrap();
            assert!(response.ok);
            assert_eq!(response.payload, SELF_TEST_ACK);
            timeout(Duration::from_secs(3), responder).await.unwrap().unwrap();
        });
        std::fs::remove_file(dir.join("mcp-ipc.json")).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn mcp_probe_skips_screenshot_when_ipc_fails_or_target_is_missing() {
        let disconnected = tauri::async_runtime::block_on(run_self_test(Some("explicit-target"), IpcCheck::Failed, |_| async {
            panic!("do not touch the target if the IPC probe fails");
        }));
        assert_eq!(disconnected.screenshot, ScreenshotCheck::Skipped);
        let no_target = tauri::async_runtime::block_on(run_self_test(None, IpcCheck::Passed, |_| async {
            panic!("do not fall back to an Agent or implicit target");
        }));
        assert_eq!(no_target.screenshot, ScreenshotCheck::NoTarget);
    }

    #[test]
    fn mcp_probe_only_checks_the_explicit_target_and_returns_no_data() {
        let result = tauri::async_runtime::block_on(run_self_test(Some("private-serial"), IpcCheck::Passed, |target| async move {
            assert_eq!(target, "private-serial");
            false
        }));
        assert_eq!(serde_json::to_value(result).unwrap(), json!({
            "ipc": "passed", "screenshot": "failed"
        }));
    }

    #[test]
    fn mcp_probe_and_untrusted_ipc_do_not_count_as_agent_requests() {
        let request = |token: &str, tool: &str| serde_json::to_string(&IpcRequest {
            token: token.into(), tool: tool.into(), arguments: "{}".into(),
        }).unwrap();
        let mut activity = 0;
        let mut dispatch = |_: &str, _: &serde_json::Value| -> Result<serde_json::Value, String> {
            activity += 1;
            Ok(json!({}))
        };
        assert!(!handle_ipc_request(&request("bad", "slate_list_devices"), "good", true, &mut dispatch).ok);
        assert!(handle_ipc_request(&request("good", SELF_TEST_TOOL), "good", true, &mut dispatch).ok);
        assert!(!handle_ipc_request(&request("good", SELF_TEST_TOOL), "good", false, &mut dispatch).ok);
        assert!(handle_ipc_request(&request("good", "slate_list_devices"), "good", true, &mut dispatch).ok);
        assert_eq!(activity, 1);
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
    let response = handle_ipc_request(&line, token, mcp_enabled(), |tool, args| {
        app.state::<CommandServiceState>().record_agent_request();
        execute_tool(app, tool, args, data_dir)
    });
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
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_PIPE_CONNECTED, INVALID_HANDLE_VALUE};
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
        // A client can connect after CreateNamedPipeW but before the blocking
        // ConnectNamedPipe call; Windows reports that successful race as 535.
        if connected != 0 || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED {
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
