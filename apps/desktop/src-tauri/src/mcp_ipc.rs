//! Loopback IPC server for the MCP bridge.
//!
//! Bound to 127.0.0.1 on an OS-assigned port; a random token is written to the
//! current-user app data directory. The bridge reads the handshake file and
//! sends tool calls. Only read-only tools are implemented here; mutating tools
//! require a GUI-granted lease and are explicitly rejected (no bypass path).

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use device_console_mcp_bridge::ipc::{
    generate_token, write_endpoint, IpcEndpoint, IpcRequest, IpcResponse, IPC_VERSION,
};
use serde_json::json;
use tauri::Manager;

use crate::device_discovery::device_console_list_devices;
use crate::screenshot::capture_screenshot_to;

fn app_data_dir(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    app.path()
        .app_data_dir()
        .map_err(|e| format!("app data dir: {e}"))
}

/// Execute a tool by name. Only read-only tools are allowed here.
fn execute_tool(
    tool: &str,
    arguments: &serde_json::Value,
    data_dir: &std::path::Path,
) -> Result<serde_json::Value, String> {
    match tool {
        "device.list" => {
            let devices =
                device_console_list_devices().map_err(|e| format!("device.list failed: {e}"))?;
            let values: Vec<serde_json::Value> = devices
                .iter()
                .filter_map(|d| serde_json::to_value(d).ok())
                .collect();
            Ok(json!({ "devices": values }))
        }
        "device.screenshot" => {
            let serial = arguments
                .get("serial")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "serial is required".to_string())?;
            let view = capture_screenshot_to(data_dir, serial)
                .map_err(|e| format!("screenshot failed: {e}"))?;
            Ok(json!({
                "path": view.path,
                "width": view.width,
                "height": view.height,
                "bytes": view.bytes,
            }))
        }
        "get_task" | "cancel_task" => Err(
            "task tools require a GUI session ledger; not available over IPC".to_string(),
        ),
        "device.tap" | "input_text" | "batch_commands" => Err(
            "mutating tools require a GUI-granted control lease; use the desktop UI".to_string(),
        ),
        other => Err(format!("tool not available over IPC: {other}")),
    }
}

fn handle_client(stream: std::net::TcpStream, token: &str, data_dir: &std::path::Path) {
    let peer = match stream.peer_addr() {
        Ok(addr) => addr,
        Err(_) => return,
    };
    if !peer.ip().is_loopback() {
        return;
    }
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

/// Start the IPC server. The background loop exits when the process ends.
pub fn start_mcp_ipc(app: &tauri::AppHandle) -> Result<JoinHandle<()>, String> {
    let dir = app_data_dir(app)?;
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("bind ipc: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("local addr: {e}"))?
        .port();
    let token = generate_token();
    let endpoint = IpcEndpoint {
        version: IPC_VERSION,
        port,
        token: token.clone(),
    };
    write_endpoint(&dir, &endpoint)?;

    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = stop.clone();
    let token_thread = token.clone();
    let data_dir_thread = dir.clone();

    let handle = thread::spawn(move || {
        let _ = listener.set_nonblocking(true);
        while !stop_thread.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((stream, _)) => handle_client(stream, &token_thread, &data_dir_thread),
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(std::time::Duration::from_millis(50));
                }
                Err(_) => break,
            }
        }
    });
    Ok(handle)
}
