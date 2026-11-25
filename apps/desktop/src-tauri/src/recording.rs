//! On-demand device screen recording via `adb shell screenrecord`.
//!
//! This produces a full-resolution MP4 artifact, separate from the low-latency
//! WebCodecs preview. Recording is bounded (time limit) so a stalled session
//! cannot occupy the device indefinitely. Direction-change segmentation and
//! disk-full recovery are not implemented and reported honestly.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
#[cfg(windows)]
use std::os::windows::process::CommandExt;

use serde::Serialize;
use tauri::Manager;

const MAX_SECONDS: u64 = 180;
const REMOTE_PATH: &str = "/sdcard/slate-recording.mp4";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingView {
    pub path: String,
    pub bytes: u64,
    pub seconds: u64,
}

fn adb_command() -> Command {
    let mut command = Command::new("adb");
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    command
}

fn validate_serial(serial: &str) -> Result<(), String> {
    if serial.trim().is_empty() || !serial.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.') {
        return Err("invalid serial".to_string());
    }
    Ok(())
}

fn timestamp_name(seconds: u64) -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("recording-{secs}-{seconds}s.mp4")
}

/// Probe whether `screenrecord` is on the device PATH. Read-only: a missing
/// binary yields `false` so the UI does not present a broken button, while
/// adb transport failures (offline/missing device) surface as errors instead
/// of being misreported as a missing capability.
#[tauri::command]
pub fn device_console_recording_support(serial: String) -> Result<bool, String> {
    validate_serial(&serial)?;
    let output = adb_command()
        .args(["-s", &serial, "shell", "command", "-v", "screenrecord"])
        .output()
        .map_err(|e| format!("probe failed: {e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    if !stdout.lines().next().unwrap_or_default().trim().is_empty() {
        return Ok(true);
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stderr = stderr.trim();
    if stderr.is_empty() {
        // The shell answered but `screenrecord` is absent (some OEM images
        // ship without it): the capability is genuinely unavailable.
        return Ok(false);
    }
    Err(format!("probe failed: {stderr}"))
}

/// Record the device screen for up to `seconds` (bounded to 1..=180) and pull
/// the MP4 into the app data directory. Synchronous: the Tauri command runs on
/// a worker thread (async command) so the UI stays responsive.

#[tauri::command]
pub async fn device_console_record_screen(
    app: tauri::AppHandle,
    serial: String,
    seconds: u64,
) -> Result<RecordingView, String> {
    validate_serial(&serial)?;
    let seconds = seconds.clamp(1, MAX_SECONDS);
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("app data dir: {e}"))?
        .join("recordings");
    fs::create_dir_all(&dir).map_err(|e| format!("create recordings dir: {e}"))?;

    // Clean any stale remote file from a previous interrupted session.
    let _ = adb_command()
        .args(["-s", &serial, "shell", "rm", "-f", REMOTE_PATH])
        .output();

    let record = tauri::async_runtime::spawn_blocking({
        let serial = serial.clone();
        move || {
            adb_command()
                .args([
                    "-s", &serial, "shell", "screenrecord", "--time-limit",
                    &seconds.to_string(), REMOTE_PATH,
                ])
                .output()
        }
    })
    .await
    .map_err(|e| format!("record task failed: {e}"))?
    .map_err(|e| format!("failed to run screenrecord: {e}"))?;
    if !record.status.success() {
        let stderr = String::from_utf8_lossy(&record.stderr);
        return Err(format!("screenrecord failed: {}", stderr.trim()));
    }

    let local: PathBuf = dir.join(timestamp_name(seconds));
    let pull = adb_command()
        .args(["-s", &serial, "pull", REMOTE_PATH, &local.to_string_lossy()])
        .output()
        .map_err(|e| format!("failed to pull recording: {e}"))?;
    if !pull.status.success() {
        let stderr = String::from_utf8_lossy(&pull.stderr);
        return Err(format!("pull recording failed: {}", stderr.trim()));
    }
    let bytes = fs::metadata(&local).map(|m| m.len()).unwrap_or(0);
    if bytes == 0 {
        return Err("recording artifact is empty".to_string());
    }
    // Best-effort remote cleanup; failure does not invalidate the local artifact.
    let _ = adb_command()
        .args(["-s", &serial, "shell", "rm", "-f", REMOTE_PATH])
        .output();
    Ok(RecordingView {
        path: local.to_string_lossy().to_string(),
        bytes,
        seconds,
    })
}
