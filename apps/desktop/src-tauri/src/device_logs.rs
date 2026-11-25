use std::process::Command;
#[cfg(windows)]
use std::os::windows::process::CommandExt;

use device_console_android::logs::{classify_crash_line, CrashSource};
use serde::Serialize;

fn adb_command() -> Command {
    let mut command = Command::new("adb");
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    command
}

const DEFAULT_MAX_LINES: usize = 300;
const MAX_ALLOWED_LINES: usize = 2000;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogLineView {
    pub text: String,
    pub crash_source: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceLogView {
    pub serial: String,
    pub source: String,
    pub lines: Vec<LogLineView>,
    pub crash_count: usize,
    pub truncated: bool,
}

/// Validate a logcat tag filter. Only simple tag tokens are accepted; no
/// shell metacharacters, so the value cannot inject additional adb arguments.
fn validate_filter(filter: &str) -> Result<(), String> {
    if filter.is_empty() {
        return Ok(());
    }
    let valid = filter
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-' || b == b':');
    if valid {
        Ok(())
    } else {
        Err("invalid log filter".to_string())
    }
}

/// Read a bounded tail of the device log buffer with `logcat -d -t N`.
///
/// Read-only. Crash lines are classified by source but their absence is never
/// reported as "no crashes": the UI must say "not collected in this window".
#[tauri::command]
pub fn device_console_device_logs(
    serial: String,
    filter: Option<String>,
    max_lines: Option<usize>,
) -> Result<DeviceLogView, String> {
    if serial.trim().is_empty() {
        return Err("serial must not be empty".to_string());
    }
    let filter = filter.unwrap_or_default();
    validate_filter(&filter)?;
    let limit = max_lines
        .unwrap_or(DEFAULT_MAX_LINES)
        .clamp(1, MAX_ALLOWED_LINES);

    let mut args: Vec<String> = vec![
        "-s".to_string(),
        serial.clone(),
        "logcat".to_string(),
        "-d".to_string(),
        "-t".to_string(),
        limit.to_string(),
    ];
    if !filter.is_empty() {
        args.push(filter.clone());
    }
    let output = adb_command()
        .args(&args)
        .output()
        .map_err(|error| format!("failed to run logcat: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("logcat failed: {}", stderr.trim()));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut lines = Vec::new();
    let mut crash_count = 0usize;
    for raw in stdout.lines() {
        let text = raw.trim_end().to_string();
        if text.is_empty() {
            continue;
        }
        let crash_source: Option<CrashSource> = classify_crash_line(&text);
        if crash_source.is_some() {
            crash_count += 1;
        }
        lines.push(LogLineView {
            text,
            crash_source: crash_source.map(|source| source.label().to_string()),
        });
    }
    let truncated = lines.len() >= limit;
    Ok(DeviceLogView {
        serial,
        source: "logcat -d".to_string(),
        lines,
        crash_count,
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_safe_filters() {
        assert!(validate_filter("").is_ok());
        assert!(validate_filter("AndroidRuntime").is_ok());
        assert!(validate_filter("com.example.app").is_ok());
    }

    #[test]
    fn rejects_shell_metacharacters() {
        assert!(validate_filter("a; rm -rf /").is_err());
        assert!(validate_filter("a b").is_err());
        assert!(validate_filter("a$b").is_err());
    }
}
