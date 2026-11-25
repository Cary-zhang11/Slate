use std::io::{self, Read, Write};
use std::path::PathBuf;

use device_console_mcp_bridge::ipc::{call_tool, read_endpoint};
use device_console_mcp_bridge::manifest::ToolManifest;
use device_console_mcp_bridge::protocol::{
    argument_digest, error_response, extract_approval, BridgeSession, ERR_PROTOCOL,
};
use device_console_mcp_bridge::stdio::LineFrameReader;

const READ_CHUNK: usize = 8192;
const MAX_LINE_BYTES: usize = 1024 * 1024;

/// Resolve the desktop app data dir that holds the IPC handshake file.
fn ipc_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("SLATE_MCP_IPC_DIR") {
        return PathBuf::from(dir);
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        return PathBuf::from(appdata).join("com.local.deviceconsole");
    }
    PathBuf::from(".")
}

/// MCP stdio bridge.
///
/// stdout carries JSON-RPC protocol messages only. Diagnostics go to stderr.
/// initialize/tools-list are answered locally; tools/call is forwarded over
/// loopback IPC to the running desktop app's command service. If the app is
/// not running or IPC is unavailable, calls fail explicitly (no fake results).
fn main() {
    let manifest = match ToolManifest::standard() {
        Ok(value) => value,
        Err(error) => {
            eprintln!("mcp bridge: manifest init failed: {error}");
            std::process::exit(1);
        }
    };
    let dir = ipc_dir();
    let token = match read_endpoint(&dir) {
        Ok(endpoint) => Some(endpoint.token),
        Err(error) => {
            eprintln!("mcp bridge: desktop IPC not available: {error}");
            None
        }
    };

    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let mut reader = LineFrameReader::new(MAX_LINE_BYTES).expect("static limit");
    let mut buffer = [0u8; READ_CHUNK];
    // Persist the negotiated protocol generation across the session so result
    // shape matches the host's dialect (legacy vs current structuredContent).
    let mut session = BridgeSession::new();

    loop {
        let count = match stdin.lock().read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) => {
                eprintln!("mcp bridge: stdin read error: {error}");
                break;
            }
        };
        let frames = match reader.push(&buffer[..count]) {
            Ok(frames) => frames,
            Err(error) => {
                let response =
                    error_response(None, ERR_PROTOCOL, &format!("framing error: {error}"));
                let _ = writeln!(out, "{response}");
                let _ = out.flush();
                eprintln!("mcp bridge: framing error: {error}");
                continue;
            }
        };
        for frame in frames {
            let text = String::from_utf8_lossy(&frame);
            let backend = |tool: &str, arguments: &str| -> Result<String, String> {
                let approval = extract_approval(arguments);
                eprintln!(
                    "mcp audit: tool={tool} digest={} session={:?} lease={:?} gen={:?} expires={:?}",
                    argument_digest(arguments),
                    approval.session_id,
                    approval.control_lease,
                    approval.snapshot_generation,
                    approval.approver_expires_at,
                );
                let token = token
                    .as_ref()
                    .ok_or_else(|| "desktop app is not running (no IPC token)".to_string())?;
                let response = call_tool(&dir, token, tool, arguments)?;
                if response.ok {
                    Ok(response.payload)
                } else {
                    Err(response.payload)
                }
            };
            let response = session.handle(&manifest, &text, &backend);
            if response.is_empty() {
                // Notification: JSON-RPC forbids responding.
                continue;
            }
            if writeln!(out, "{response}").is_err() || out.flush().is_err() {
                eprintln!("mcp bridge: stdout write failed");
                return;
            }
        }
    }
}
