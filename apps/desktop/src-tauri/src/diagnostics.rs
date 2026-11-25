//! Opt-in, sanitized diagnostics export.
//!
//! There is **no passive collection or telemetry**: a bundle is produced only
//! when the user explicitly chooses "export diagnostics". Everything sensitive
//! is redacted before anything is written — device serials become stable
//! placeholders, loopback tokens and user-profile paths are stripped. The MCP
//! handshake token and endpoint file are never included.

use std::path::PathBuf;

use serde::Serialize;
use tauri::Manager;

/// A redacted, shareable diagnostics bundle.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticsView {
    /// Where the bundle was written (app data dir).
    pub path: String,
    pub bytes: usize,
    /// Number of redaction substitutions applied, so the user can see scrubbing happened.
    pub redactions: usize,
    /// The sanitized JSON that was written (returned so the UI can preview it).
    pub json: String,
}

/// Assign each distinct serial a stable `<DEVICE-N>` placeholder so the bundle
/// stays internally consistent without leaking the real serial.
fn serial_placeholders(serials: &[String]) -> Vec<(String, String)> {
    let mut seen: Vec<&String> = Vec::new();
    for serial in serials {
        if !serial.is_empty() && !seen.contains(&serial) {
            seen.push(serial);
        }
    }
    seen.into_iter()
        .enumerate()
        .map(|(index, serial)| (serial.clone(), format!("<DEVICE-{}>", index + 1)))
        .collect()
}

/// Redact sensitive fragments from free-form text. Returns the scrubbed text
/// plus the number of substitutions applied.
///
/// Order matters: serials first (so a serial that looks token-like is labeled
/// `<DEVICE-N>`, not `<TOKEN>`), then user-profile paths, then remaining long
/// token runs. Placeholders we insert are never re-scanned for token redaction.
pub fn sanitize_text(input: &str, serials: &[String]) -> (String, usize) {
    // 1. Serial redaction.
    let mut text = input.to_string();
    let mut redactions = 0usize;
    for (serial, placeholder) in serial_placeholders(serials) {
        let count = text.matches(serial.as_str()).count();
        if count > 0 {
            text = text.replace(serial.as_str(), &placeholder);
            redactions += count;
        }
    }

    // 2. User-profile path redaction: `\Users\<name>` -> `\Users\<USER>`.
    const MARKER: &str = "\\Users\\";
    let mut cleaned = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i..].starts_with(MARKER.as_bytes()) {
            let mut j = i + MARKER.len();
            while j < bytes.len() && bytes[j] != b'\\' && bytes[j] != b'/' {
                j += 1;
            }
            cleaned.push_str(MARKER);
            cleaned.push_str("<USER>");
            redactions += 1;
            i = j;
        } else {
            cleaned.push(bytes[i] as char);
            i += 1;
        }
    }

    // 3. Long token-like runs (>= 24 alphanumeric) -> <TOKEN>, skipping the
    //    `<DEVICE-N>` / `<USER>` placeholders inserted above.
    let mut result = String::with_capacity(cleaned.len());
    let cb = cleaned.as_bytes();
    let mut k = 0;
    while k < cb.len() {
        if cb[k] == b'<' {
            // Preserve a placeholder verbatim up to and including its closing '>'.
            let mut j = k;
            while j < cb.len() && cb[j] != b'>' {
                j += 1;
            }
            let end = if j < cb.len() { j + 1 } else { cb.len() };
            result.push_str(&cleaned[k..end]);
            k = end;
        } else if cb[k].is_ascii_alphanumeric() {
            let mut j = k;
            while j < cb.len() && cb[j].is_ascii_alphanumeric() {
                j += 1;
            }
            let run = &cleaned[k..j];
            if run.len() >= 24 {
                result.push_str("<TOKEN>");
                redactions += 1;
            } else {
                result.push_str(run);
            }
            k = j;
        } else {
            result.push(cb[k] as char);
            k += 1;
        }
    }

    (result, redactions)
}

/// Collect a snapshot of app + device state. The `devices` value carries real
/// serials here; the whole bundle is passed through [`sanitize_text`] before it
/// is written or returned, so redaction happens in exactly one place.
fn collect_bundle(
    app_version: &str,
    mcp_enabled: bool,
    tool_count: usize,
    devices: serde_json::Value,
) -> serde_json::Value {
    serde_json::json!({
        "schema": "slate.diagnostics/1",
        "app": {
            "name": "Device Console",
            "version": app_version,
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
        },
        "mcp": {
            "enabled": mcp_enabled,
            "tools": tool_count,
            "transport": "current-user-ipc",
        },
        "devices": devices,
        "note": "serials, tokens and user paths are redacted; no telemetry or passive collection exists",
    })
}

/// Export a sanitized diagnostics bundle into the app data dir. The export is
/// explicit and user-initiated; nothing is gathered or sent otherwise.
#[tauri::command]
pub fn device_console_export_diagnostics(
    app: tauri::AppHandle,
) -> Result<DiagnosticsView, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("app data dir: {e}"))?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("create data dir: {e}"))?;

    // Best-effort device list; absence of adb must not block the export.
    let devices_value = crate::device_discovery::device_console_list_devices()
        .ok()
        .and_then(|list| serde_json::to_value(list).ok())
        .unwrap_or_else(|| serde_json::json!([]));
    // Real serials (used only to drive redaction, never written).
    let serials: Vec<String> = devices_value
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|d| d.get("serial").and_then(|s| s.as_str()).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();

    let tool_count = device_console_mcp_bridge::manifest::ToolManifest::standard()
        .map(|m| m.names().len())
        .unwrap_or(0);
    let bundle = collect_bundle(
        env!("CARGO_PKG_VERSION"),
        crate::mcp_ipc::mcp_enabled(),
        tool_count,
        devices_value,
    );
    let raw = serde_json::to_string_pretty(&bundle).map_err(|e| format!("serialize: {e}"))?;
    let (json, redactions) = sanitize_text(&raw, &serials);

    let path: PathBuf = dir.join(format!(
        "diagnostics-{}.json",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    ));
    std::fs::write(&path, &json).map_err(|e| format!("write diagnostics: {e}"))?;

    Ok(DiagnosticsView {
        path: path.to_string_lossy().to_string(),
        bytes: json.len(),
        redactions,
        json,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serials_become_stable_placeholders() {
        let serials = vec!["AN2FUT1B24002507".to_string(), "192.168.1.5:5555".to_string()];
        let (out, n) = sanitize_text("device AN2FUT1B24002507 and AN2FUT1B24002507 again, plus 192.168.1.5:5555", &serials);
        assert!(!out.contains("AN2FUT1B24002507"));
        assert!(out.contains("<DEVICE-1>"));
        assert!(out.contains("<DEVICE-2>"));
        assert!(n >= 3);
    }

    #[test]
    fn user_profile_paths_are_redacted() {
        let (out, n) = sanitize_text(r"log at C:\Users\zhangkai15199\AppData\Roaming\x", &[]);
        assert!(!out.contains("zhangkai15199"));
        assert!(out.contains(r"\Users\<USER>"));
        assert!(n >= 1);
    }

    #[test]
    fn long_tokens_are_redacted_but_short_ids_survive() {
        let token = "a1b2c3d4e5f60718293a4b5c6d7e8f90"; // 32 hex chars
        let input = format!("token={token} id=e42 ok");
        let (out, n) = sanitize_text(&input, &[]);
        assert!(!out.contains(token));
        assert!(out.contains("<TOKEN>"));
        assert!(out.contains("id=e42"));
        assert!(n >= 1);
    }

    #[test]
    fn placeholders_are_not_double_redacted() {
        let serials = vec!["S1234567890123456789012345".to_string()];
        let (out, _) = sanitize_text("d=S1234567890123456789012345", &serials);
        // Serial redacts to <DEVICE-1>; the placeholder must not then be re-tokenized.
        assert!(out.contains("<DEVICE-1>"));
        assert!(!out.contains("<TOKEN>"));
    }
}
