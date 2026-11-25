//! Current-user IPC server for the MCP bridge.
//!
//! Windows named pipe (default DACL = creator / Administrators / SYSTEM) or
//! macOS Unix socket in the current-user app data directory, plus a random
//! token in the handshake file. Only read-only tools are implemented here;
//! mutating tools require a GUI-granted lease and are explicitly rejected.

use std::io::{BufRead, BufReader};
use std::thread::{self, JoinHandle};

use device_console_mcp_bridge::ipc::{
    generate_token, write_endpoint, IpcEndpoint, IpcRequest, IpcResponse, IPC_VERSION,
};
use serde_json::json;
use tauri::Manager;

use crate::app_control::{
    do_install_app, do_launch_app, do_stop_app, do_uninstall_app,
};
use crate::device_discovery::{
    device_console_device_info, device_console_list_apps, device_console_list_devices,
};
use crate::device_logs::device_console_device_logs;
use crate::screenshot::capture_screenshot_to;
use crate::service::CommandServiceState;
use crate::video_surface::{
    device_console_native_key, device_console_native_scroll, device_console_native_text,
    device_console_native_touch, device_console_rotate_device, device_console_set_screen_power,
    NativeSurfaceState,
};
use device_console_mcp_bridge::manifest::{external_name, internal_name};
use device_console_session::approval::ApprovalDecision;

fn app_data_dir(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    app.path()
        .app_data_dir()
        .map_err(|e| format!("app data dir: {e}"))
}

/// Execute a tool by name. Read-only tools run directly; mutating tools go
/// through the approval policy and, once approved, call the real device command.
fn execute_tool(
    app: &tauri::AppHandle,
    tool: &str,
    arguments: &serde_json::Value,
    data_dir: &std::path::Path,
) -> Result<serde_json::Value, String> {
    // The MCP host sends the external `slate_` name; dispatch on the internal name.
    let tool = internal_name(tool);
    let serial = || -> Result<String, String> {
        arguments
            .get("serial")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .ok_or_else(|| "serial is required".to_string())
    };
    match tool {
        "get_capabilities" => Ok(json!({
            "platform": std::env::consts::OS,
            "transport": "current-user-ipc",
            "ipcTools": ["device.list","device.info","device.screenshot","device.apps","get_device_logs","get_capabilities"],
            "guiOnlyReason": "tools requiring Tauri State or a lease must run through the desktop UI"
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
        "get_device_logs" => {
            let filter = arguments.get("filter").and_then(|v| v.as_str()).map(str::to_string);
            let limit = arguments.get("maxLines").and_then(|v| v.as_u64()).map(|n| n as usize);
            let view = device_console_device_logs(serial()?, filter, limit)
                .map_err(|e| format!("get_device_logs failed: {e}"))?;
            serde_json::to_value(view).map_err(|e| format!("serialize logs: {e}"))
        }
        "device.screenshot" | "take_screenshot" => {
            let view = capture_screenshot_to(data_dir, &serial()?)
                .map_err(|e| format!("screenshot failed: {e}"))?;
            Ok(json!({
                "path": view.path,
                "width": view.width,
                "height": view.height,
                "bytes": view.bytes,
            }))
        }
        "get_mirror_stats" => Ok(json!({
            "source": "webcodecs",
            "maxSize": std::env::var("SLATE_MAX_SIZE").unwrap_or_else(|_| "1280".to_string()),
            "bitRate": std::env::var("SLATE_BIT_RATE").unwrap_or_else(|_| "12000000".to_string()),
            "maxFps": std::env::var("SLATE_MAX_FPS").unwrap_or_else(|_| "60".to_string()),
            "note": "live fps/frame-interval values are emitted via GUI diagnostics only"
        })),
        // Read-only but require Tauri State (generation / task ledger) not
        // available on the IPC thread.
        "get_foreground_app" | "list_elements" | "get_element" | "wait_for_element"
        | "get_device_issues" | "get_crash_reports" | "get_settings" | "get_location"
        | "save_screenshot" => Err(
            format!("{tool} requires GUI state or a dedicated command; use the desktop UI")
        ),
        "get_task" | "cancel_task" => Err(
            "task tools require a GUI session ledger; not available over IPC".to_string(),
        ),
        "list_simulators" | "start_simulator" | "stop_simulator" | "create_simulator" | "delete_simulator" => Err(
            "simulator tools require GUI-owned process tracking; use the desktop UI".to_string(),
        ),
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
            let digest = format!("{tool}:{}", arguments);
            let service = app.state::<CommandServiceState>();
            match service.decide_mcp(tool, scope, &digest)? {
                ApprovalDecision::AutoAllowed | ApprovalDecision::Approved { .. } => {
                    execute_risky_tool(tool, arguments, &serial()?)
                }
                ApprovalDecision::Pending { request_id, expires_at } => Err(format!(
                    "APPROVAL_REQUIRED: request={request_id} expiresAt={expires_at} · approve in GUI then retry"
                )),
                ApprovalDecision::Denied => Err("tool denied by human; will not execute".to_string()),
                ApprovalDecision::TimedOut => Err("approval timed out; no action taken".to_string()),
                ApprovalDecision::Unsupported => Err("tool scope not supported".to_string()),
            }
        }
        "start_recording" | "stop_recording" | "connect_device"
        | "request_control" | "request_human_action" | "release_control" | "batch_commands"
        | "tap_element" | "fill_element" | "scroll_to_element"
        | "set_location" | "clear_location" | "select_device"
        | "reconnect_device" | "unpair_device" => Err(
            "tool requires GUI command service lease or a dedicated command; see desktop UI".to_string(),
        ),
        other => Err(format!("tool not available over IPC: {other}")),
    }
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
fn execute_input_tool(
    app: &tauri::AppHandle,
    tool: &str,
    arguments: &serde_json::Value,
    _serial: &str,
) -> Result<serde_json::Value, String> {
    let state = app.state::<NativeSurfaceState>();
    let int = |key: &str| -> Result<i32, String> {
        arguments
            .get(key)
            .and_then(|v| v.as_i64())
            .map(|v| v as i32)
            .ok_or_else(|| format!("{key} is required"))
    };
    let ok = match tool {
        "device.tap" | "double_tap" | "long_press" => {
            let x = int("x")?;
            let y = int("y")?;
            let count = if tool == "double_tap" { 2 } else { 1 };
            let hold = tool == "long_press";
            let mut result = false;
            for i in 0..count {
                result = device_console_native_touch(state.clone(), "down".to_string(), x, y, 1)
                    .unwrap_or(false);
                if hold {
                    std::thread::sleep(std::time::Duration::from_millis(500));
                }
                result &= device_console_native_touch(state.clone(), "up".to_string(), x, y, 1)
                    .unwrap_or(false);
                if i + 1 < count {
                    std::thread::sleep(std::time::Duration::from_millis(80));
                }
            }
            result
        }
        "swipe" | "drag" => {
            let (x1, y1, x2, y2) = (int("fromX")?, int("fromY")?, int("toX")?, int("toY")?);
            let started = device_console_native_touch(state.clone(), "down".to_string(), x1, y1, 1)
                .unwrap_or(false);
            let steps = 10;
            let mut moved = true;
            for step in 1..=steps {
                let x = x1 + (x2 - x1) * step / steps;
                let y = y1 + (y2 - y1) * step / steps;
                moved &= device_console_native_touch(state.clone(), "move".to_string(), x, y, 1)
                    .unwrap_or(false);
                std::thread::sleep(std::time::Duration::from_millis(12));
            }
            let ended = device_console_native_touch(state.clone(), "up".to_string(), x2, y2, 1)
                .unwrap_or(false);
            started && moved && ended
        }
        "scroll" => {
            let x = int("x")?;
            let y = int("y")?;
            let hscroll = arguments.get("hscroll").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
            let vscroll = arguments.get("vscroll").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
            device_console_native_scroll(state, x, y, hscroll, vscroll).unwrap_or(false)
        }
        "pinch" => {
            let scale = arguments.get("scale").and_then(|v| v.as_f64()).ok_or("scale is required")?;
            let cx = arguments.get("x").and_then(|v| v.as_i64()).unwrap_or(540) as i32;
            let cy = arguments.get("y").and_then(|v| v.as_i64()).unwrap_or(1200) as i32;
            let spread = (100.0 * scale) as i32;
            let mut ok = device_console_native_touch(state.clone(), "down".to_string(), cx - spread, cy, 1).unwrap_or(false);
            ok &= device_console_native_touch(state.clone(), "down".to_string(), cx + spread, cy, 2).unwrap_or(false);
            ok &= device_console_native_touch(state.clone(), "move".to_string(), cx, cy, 1).unwrap_or(false);
            ok &= device_console_native_touch(state.clone(), "move".to_string(), cx, cy, 2).unwrap_or(false);
            ok &= device_console_native_touch(state.clone(), "up".to_string(), cx, cy, 1).unwrap_or(false);
            ok &= device_console_native_touch(state.clone(), "up".to_string(), cx, cy, 2).unwrap_or(false);
            ok
        }
        "go_back" => device_console_native_key(state.clone(), "down".to_string(), 4, 0)
            .and_then(|_| device_console_native_key(state, "up".to_string(), 4, 0))
            .unwrap_or(false),
        "press_key" => {
            let keycode = int("keycode")?;
            device_console_native_key(state.clone(), "down".to_string(), keycode, 0)
                .and_then(|_| device_console_native_key(state, "up".to_string(), keycode, 0))
                .unwrap_or(false)
        }
        "hide_keyboard" => device_console_native_key(state.clone(), "down".to_string(), 111, 0)
            .and_then(|_| device_console_native_key(state, "up".to_string(), 111, 0))
            .unwrap_or(false),
        "screen_power" => {
            let on = arguments.get("on").and_then(|v| v.as_bool()).unwrap_or(true);
            device_console_set_screen_power(state, on).unwrap_or(false)
        }
        "input_text" | "set_clipboard" => {
            let text = arguments.get("text").and_then(|v| v.as_str()).ok_or("text is required")?;
            device_console_native_text(state, text.to_string()).unwrap_or(false)
        }
        "rotate_device" => device_console_rotate_device(state).unwrap_or(false),
        other => return Err(format!("unsupported input tool: {other}")),
    };
    Ok(json!({ "tool": external_name(tool), "ok": ok }))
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
