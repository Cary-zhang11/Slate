use std::fs;
use std::path::PathBuf;
use std::process::Command;
#[cfg(windows)]
use std::os::windows::process::CommandExt;

use device_console_android::apps::parse_png_size;
use serde::Serialize;
use tauri::Manager;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenshotView {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
}

fn adb_command() -> Command {
    let mut command = Command::new("adb");
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    command
}

fn validate_serial(serial: &str) -> Result<(), String> {
    if serial.trim().is_empty() {
        return Err("serial must not be empty".to_string());
    }
    Ok(())
}

fn timestamp_name() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("screenshot-{secs}.png")
}

/// Capture a full-resolution PNG from the device via `adb exec-out screencap -p`.
///
/// This is intentionally separate from the live WebCodecs preview: the preview
/// is downscaled for responsiveness, while this is an on-demand original-size
/// artifact. Raw device bytes are validated as PNG before being written.
/// Capture a screenshot into the given directory. AppHandle-free so it can be
/// called from both the Tauri command and the IPC server thread.
pub fn capture_screenshot_to(dir: &std::path::Path, serial: &str) -> Result<ScreenshotView, String> {
    validate_serial(serial)?;
    let output = adb_command()
        .args(["-s", serial, "exec-out", "screencap", "-p"])
        .output()
        .map_err(|error| format!("failed to run screencap: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("screencap failed: {}", stderr.trim()));
    }
    let (width, height) = parse_png_size(&output.stdout)
        .ok_or_else(|| "screencap did not return a valid PNG".to_string())?;

    let dir = dir.join("screenshots");
    fs::create_dir_all(&dir).map_err(|error| format!("cannot create screenshot dir: {error}"))?;
    let path: PathBuf = dir.join(timestamp_name());
    fs::write(&path, &output.stdout)
        .map_err(|error| format!("cannot write screenshot: {error}"))?;

    let bytes = output.stdout.len() as u64;
    eprintln!(
        "screenshot: serial={serial} {}x{} bytes={bytes} path={}",
        width,
        height,
        path.display()
    );
    Ok(ScreenshotView {
        path: path.to_string_lossy().to_string(),
        width,
        height,
        bytes,
    })
}

#[tauri::command]
pub fn device_console_capture_screenshot(
    app: tauri::AppHandle,
    serial: String,
) -> Result<ScreenshotView, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|error| format!("app data dir unavailable: {error}"))?;
    capture_screenshot_to(&dir, &serial)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_serial() {
        assert!(validate_serial(" ").is_err());
        assert!(validate_serial("AN2FUT1B24002507").is_ok());
    }

    #[test]
    fn screenshot_name_has_png_extension() {
        assert!(timestamp_name().ends_with(".png"));
        assert!(timestamp_name().starts_with("screenshot-"));
    }
}
