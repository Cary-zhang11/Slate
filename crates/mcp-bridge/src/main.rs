use std::io::{self, BufRead, Write};

use device_console_mcp_bridge::manifest::ToolManifest;
use device_console_mcp_bridge::protocol::{error_response, handle_line, ERR_PROTOCOL};
use device_console_mcp_bridge::stdio::LineFrameReader;

const MAX_LINE_BYTES: usize = 1024 * 1024;

/// MCP stdio bridge.
///
/// stdout carries JSON-RPC protocol messages only. All diagnostics go to
/// stderr. The bridge answers initialize/tools-list locally; tools/call is
/// rejected with an explicit error until the desktop command-service IPC is
/// connected, so no unimplemented capability is presented as working.
fn main() {
    let manifest = match ToolManifest::standard() {
        Ok(value) => value,
        Err(error) => {
            eprintln!("mcp bridge: manifest init failed: {error}");
            std::process::exit(1);
        }
    };
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let mut reader = LineFrameReader::new(MAX_LINE_BYTES).expect("static limit");

    for line_result in stdin.lock().lines() {
        let line = match line_result {
            Ok(value) => value,
            Err(error) => {
                eprintln!("mcp bridge: stdin read error: {error}");
                break;
            }
        };
        let bytes = line.as_bytes();
        let frames = match reader.push(bytes) {
            Ok(frames) => frames,
            Err(error) => {
                let response = error_response(None, ERR_PROTOCOL, &format!("framing error: {error}"));
                let _ = writeln!(out, "{response}");
                let _ = out.flush();
                eprintln!("mcp bridge: framing error: {error}");
                continue;
            }
        };
        for frame in frames {
            let text = String::from_utf8_lossy(&frame);
            let response = handle_line(&manifest, &text);
            if writeln!(out, "{response}").is_err() || out.flush().is_err() {
                eprintln!("mcp bridge: stdout write failed");
                return;
            }
        }
    }
}
