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

use crate::device_discovery::{
    device_console_device_info, device_console_list_apps, device_console_list_devices,
};
use crate::device_logs::device_console_device_logs;
use crate::screenshot::capture_screenshot_to;

fn app_data_dir(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    app.path()
        .app_data_dir()
        .map_err(|e| format!("app data dir: {e}"))
}

/// Execute a tool by name. Only read-only tools that need no Tauri State are
/// implemented here; all others return an explicit reason (never a fake ok).
fn execute_tool(
    tool: &str,
    arguments: &serde_json::Value,
    data_dir: &std::path::Path,
) -> Result<serde_json::Value, String> {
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
        "device.screenshot" => {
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
        "get_foreground_app" | "list_elements" => Err(
            format!("{tool} requires a GUI snapshot generation; use the desktop UI")
        ),
        "get_task" | "cancel_task" => Err(
            "task tools require a GUI session ledger; not available over IPC".to_string(),
        ),
        "list_simulators" | "start_simulator" | "stop_simulator" | "create_simulator" | "delete_simulator" => Err(
            "simulator tools require GUI-owned process tracking; use the desktop UI".to_string(),
        ),
        // All mutating tools need a lease from the GUI command service.
        "connect_device" | "device.tap" | "double_tap" | "long_press" | "swipe" | "drag"
        | "pinch" | "go_back" | "input_text" | "set_clipboard" | "launch_app" | "stop_app"
        | "install_app" | "uninstall_app" | "open_url" | "open_settings" | "start_recording"
        | "stop_recording" | "request_control" | "request_human_action" | "release_control"
        | "batch_commands" => Err(
            "mutating tools require a GUI-granted control lease; use the desktop UI".to_string(),
        ),
        other => Err(format!("tool not available over IPC: {other}")),
    }
}

fn handle_client<S: std::io::Read + std::io::Write>(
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
            match execute_tool(&request.tool, &args, data_dir) {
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

    let handle = thread::spawn(move || {
        #[cfg(windows)]
        serve_named_pipe(&path, &token_thread, &data_dir_thread);
        #[cfg(not(windows))]
        serve_unix_socket(&path, &token_thread, &data_dir_thread);
    });
    Ok(handle)
}

#[cfg(windows)]
fn serve_named_pipe(path: &str, token: &str, data_dir: &std::path::Path) {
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
            handle_client(&mut file, token, data_dir);
            unsafe { windows_sys::Win32::Foundation::CloseHandle(handle) };
            std::mem::forget(file);
        } else {
            unsafe { windows_sys::Win32::Foundation::CloseHandle(handle) };
        }
    }
}

#[cfg(not(windows))]
fn serve_unix_socket(path: &str, token: &str, data_dir: &std::path::Path) {
    use std::os::unix::net::UnixListener;
    let listener = match UnixListener::bind(path) {
        Ok(listener) => listener,
        Err(_) => return,
    };
    for stream in listener.incoming() {
        match stream {
            Ok(mut stream) => handle_client(&mut stream, token, data_dir),
            Err(_) => break,
        }
    }
}
