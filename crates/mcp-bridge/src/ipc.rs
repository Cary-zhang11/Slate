//! Current-user IPC shared by the desktop app (server) and MCP bridge (client).
//!
//! Transport: Windows named pipe (`\\.\pipe\...`) with default DACL restricted
//! to the creating user / administrators / SYSTEM; macOS Unix domain socket in
//! the current-user app data directory. A random token in the handshake file is
//! an additional capability check. `clientInfo` from MCP is never trusted.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Handshake file written by the desktop app and read by the bridge.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IpcEndpoint {
    pub version: u32,
    /// "named-pipe" on Windows, "unix" on macOS/Linux.
    pub transport: String,
    /// Named pipe path or Unix socket path.
    pub path: String,
    pub token: String,
}

pub const IPC_VERSION: u32 = 2;

/// Persist the endpoint file. The caller must place it in a current-user-only
/// directory (app data dir). We write with a fresh temp file + rename to avoid
/// a partially written token being read.
pub fn write_endpoint(dir: &Path, endpoint: &IpcEndpoint) -> Result<PathBuf, String> {
    fs::create_dir_all(dir).map_err(|e| format!("create ipc dir: {e}"))?;
    let path = dir.join("mcp-ipc.json");
    let tmp = dir.join("mcp-ipc.json.tmp");
    let json = serde_json::to_string(endpoint).map_err(|e| format!("serialize endpoint: {e}"))?;
    fs::write(&tmp, json).map_err(|e| format!("write endpoint: {e}"))?;
    fs::rename(&tmp, &path).map_err(|e| format!("rename endpoint: {e}"))?;
    Ok(path)
}

pub fn read_endpoint(dir: &Path) -> Result<IpcEndpoint, String> {
    let path = dir.join("mcp-ipc.json");
    let text = fs::read_to_string(&path).map_err(|e| format!("read ipc endpoint: {e}"))?;
    let endpoint: IpcEndpoint =
        serde_json::from_str(&text).map_err(|e| format!("parse ipc endpoint: {e}"))?;
    if endpoint.version != IPC_VERSION {
        return Err(format!("unsupported IPC version: {}", endpoint.version));
    }
    Ok(endpoint)
}

pub fn remove_endpoint(dir: &Path) {
    let _ = fs::remove_file(dir.join("mcp-ipc.json"));
}

/// A tool call forwarded over IPC. Arguments are a JSON object string; the
/// desktop side validates names and fields before touching any device.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IpcRequest {
    pub token: String,
    pub tool: String,
    /// JSON object with tool-specific arguments.
    pub arguments: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IpcResponse {
    pub ok: bool,
    /// JSON value string on success; error code/message on failure.
    pub payload: String,
}

/// Generate a random token without external crates. Uses system time + process
/// id mixed through a simple xorshift; adequate as a local capability when
/// combined with current-user directory ACL (not used as cryptography).
pub fn generate_token() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let pid = std::process::id() as u64;
    let mut state = nanos ^ (pid << 32) ^ 0x9E37_79B9_7F4A_7C15;
    let mut out = String::with_capacity(32);
    for _ in 0..4 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        out.push_str(&format!("{:016x}", state));
    }
    out
}

/// Send one line and read one response line over an already-connected stream.
fn exchange<S: std::io::Read + std::io::Write>(
    stream: &mut S,
    request: &IpcRequest,
) -> Result<IpcResponse, String> {
    use std::io::{BufRead, BufReader};
    let json = serde_json::to_string(request).map_err(|e| format!("serialize ipc request: {e}"))?;
    stream
        .write_all(format!("{json}\n").as_bytes())
        .map_err(|e| format!("ipc write: {e}"))?;
    stream.flush().map_err(|e| format!("ipc flush: {e}"))?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader
        .read_line(&mut line)
        .map_err(|e| format!("ipc read: {e}"))?;
    serde_json::from_str(line.trim()).map_err(|e| format!("ipc parse response: {e}"))
}

/// Call a tool over current-user IPC. Reads the endpoint handshake from `dir`,
/// connects using the platform transport, sends one request line, reads one
/// response line.
pub fn call_tool(dir: &Path, token: &str, tool: &str, arguments: &str) -> Result<IpcResponse, String> {
    let endpoint = read_endpoint(dir)?;
    if endpoint.token != token {
        return Err("IPC token mismatch".to_string());
    }
    let request = IpcRequest {
        token: token.to_string(),
        tool: tool.to_string(),
        arguments: arguments.to_string(),
    };
    #[cfg(windows)]
    {
        call_tool_windows(&endpoint.path, &request)
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::net::UnixStream;
        let mut stream = UnixStream::connect(&endpoint.path)
            .map_err(|e| format!("connect unix socket: {e}"))?;
        exchange(&mut stream, &request)
    }
}

#[cfg(windows)]
fn call_tool_windows(path: &str, request: &IpcRequest) -> Result<IpcResponse, String> {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FILE_SHARE_NONE, OPEN_EXISTING};
    use windows_sys::core::PCWSTR;
    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr() as PCWSTR,
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_NONE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err("connect named pipe failed".to_string());
    }
    let mut file = unsafe { std::fs::File::from_raw_handle(handle as isize as *mut std::ffi::c_void) };
    let result = exchange(&mut file, request);
    unsafe { windows_sys::Win32::Foundation::CloseHandle(handle) };
    std::mem::forget(file);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_roundtrip() {
        let dir = std::env::temp_dir().join(format!("slate-ipc-test-{}", std::process::id()));
        let endpoint = IpcEndpoint {
            version: IPC_VERSION,
            transport: "named-pipe".to_string(),
            path: r"\\.\pipe\slate-mcp-test".to_string(),
            token: "abc".to_string(),
        };
        write_endpoint(&dir, &endpoint).expect("write");
        let read = read_endpoint(&dir).expect("read");
        assert_eq!(read, endpoint);
        remove_endpoint(&dir);
        let _ = fs::remove_dir(&dir);
    }

    #[test]
    fn rejects_wrong_version() {
        let dir = std::env::temp_dir().join(format!("slate-ipc-ver-{}", std::process::id()));
        let endpoint = IpcEndpoint {
            version: 99,
            transport: "unix".to_string(),
            path: "/tmp/slate.sock".to_string(),
            token: "x".to_string(),
        };
        write_endpoint(&dir, &endpoint).expect("write");
        assert!(read_endpoint(&dir).is_err());
        remove_endpoint(&dir);
        let _ = fs::remove_dir(&dir);
    }

    #[test]
    fn token_is_nonempty_and_varies() {
        let a = generate_token();
        let b = generate_token();
        assert_eq!(a.len(), 64);
        assert_ne!(a, b);
    }
}
