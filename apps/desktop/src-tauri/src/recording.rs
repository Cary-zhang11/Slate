//! On-demand device screen recording.
//!
//! Primary channel: `adb shell screenrecord` (device-side encoder). Fallback
//! channel: the bundled scrcpy with `--record`, used when the OEM image lacks
//! the `screenrecord` binary (the HONOR NTH-AN00 test device is such a case).
//! Both channels are bounded by a time limit so a stalled session cannot
//! occupy the device indefinitely. Direction-change segmentation and
//! disk-full recovery are not implemented and reported honestly.

use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::process::{Command, Stdio};
#[cfg(windows)]
use std::os::windows::process::CommandExt;

use serde::Serialize;
use tauri::Manager;

const MAX_SECONDS: u64 = 180;
const REMOTE_PATH: &str = "/sdcard/slate-recording.mp4";
/// scrcpy needs a few seconds of startup before the first frame reaches the
/// mp4 muxer; a shorter limit records zero frames and yields an empty file.
const SCRCPY_MIN_SECONDS: u64 = 5;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingView {
    pub path: String,
    pub bytes: u64,
    pub seconds: u64,
    /// `screenrecord` (device-side) or `scrcpy` (host-side fallback).
    pub channel: String,
}

fn adb_command() -> Command {
    let mut command = Command::new("adb");
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    command
}

fn validate_serial(serial: &str) -> Result<(), String> {
    if serial.trim().is_empty()
        || !serial
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.')
    {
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

/// Is `screenrecord` on the device PATH? A missing binary yields `false`,
/// while adb transport failures (offline/missing device) surface as errors
/// instead of being misreported as a missing capability.
pub(crate) fn screenrecord_on_path(serial: &str) -> Result<bool, String> {
    let output = adb_command()
        .args(["-s", serial, "shell", "command", "-v", "screenrecord"])
        .output()
        .map_err(|e| format!("probe failed: {e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    if !stdout.lines().next().unwrap_or_default().trim().is_empty() {
        return Ok(true);
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stderr = stderr.trim();
    if stderr.is_empty() {
        return Ok(false);
    }
    Err(format!("probe failed: {stderr}"))
}

/// Report whether recording is possible at all: device-side `screenrecord`, or
/// the host-side scrcpy fallback when the binary is bundled.
#[tauri::command]
pub fn device_console_recording_support(serial: String) -> Result<bool, String> {
    validate_serial(&serial)?;
    if screenrecord_on_path(&serial)? {
        return Ok(true);
    }
    Ok(crate::media::scrcpy_exe().is_ok())
}

/// Record the device screen for up to `seconds` (bounded to 1..=180) into the
/// app data directory. Synchronous: the Tauri command runs on a worker thread
/// (async command) so the UI stays responsive.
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

    if !screenrecord_on_path(&serial)? {
        return record_screen_via_scrcpy(&serial, seconds, &dir).await;
    }

    // Primary channel: device-side screenrecord, then pull the artifact.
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
        channel: "screenrecord".to_string(),
    })
}

/// Host-side fallback: bundled scrcpy streams and records locally, so no
/// device-side recording binary is required. The mp4 is finalized when scrcpy
/// reaches its `--time-limit`; the process is joined before returning.
async fn record_screen_via_scrcpy(
    serial: &str,
    seconds: u64,
    dir: &Path,
) -> Result<RecordingView, String> {
    let exe = crate::media::scrcpy_exe().map_err(|e| {
        format!("device lacks screenrecord and the bundled scrcpy is unavailable: {e}")
    })?;
    let seconds = seconds.max(SCRCPY_MIN_SECONDS);
    let local = dir.join(timestamp_name(seconds));
    let record_arg = format!("--record={}", local.to_string_lossy());
    let limit_arg = format!("--time-limit={seconds}");
    let serial = serial.to_string();
    let local_for_task = local.clone();

    let output = tauri::async_runtime::spawn_blocking(move || {
        let mut command = Command::new(exe);
        #[cfg(windows)]
        command.creation_flags(0x0800_0000);
        command
            .args([
                "-s", &serial, "--no-window", "--no-control", "--no-audio",
                &record_arg, &limit_arg,
            ])
            // A GUI-subsystem parent hands scrcpy an invalid stdin handle and
            // it blocks forever before the first frame; NUL-stdin avoids that.
            .stdin(Stdio::null())
            .output()
    })
    .await
    .map_err(|e| format!("record task failed: {e}"))?
    .map_err(|e| format!("failed to run scrcpy recorder: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let _ = fs::remove_file(&local_for_task);
        return Err(format!("scrcpy recording failed: {}", stderr.trim()));
    }
    let bytes = fs::metadata(&local_for_task).map(|m| m.len()).unwrap_or(0);
    if bytes == 0 {
        let _ = fs::remove_file(&local_for_task);
        return Err(format!(
            "scrcpy recorded no frames within {seconds}s (device startup can exceed the limit; retry with a longer duration)"
        ));
    }
    Ok(RecordingView {
        path: local_for_task.to_string_lossy().to_string(),
        bytes,
        seconds,
        channel: "scrcpy".to_string(),
    })
}