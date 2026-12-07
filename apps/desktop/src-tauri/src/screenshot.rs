use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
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
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("screenshot-{nanos}-{}-{sequence}.png", std::process::id())
}

/// 把 PNG 原始字节放进 Windows 剪贴板（注册 "PNG" 格式）。
/// 现代应用（钉钉/微信/QQ/浏览器等）粘贴时都认 PNG 格式，无需解码成 DIB。
/// 失败不影响截图本身（文件已保存），由调用方记日志。
#[cfg(windows)]
fn copy_png_to_clipboard(png: &[u8]) -> Result<(), String> {
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

    unsafe {
        let name: Vec<u16> = "PNG\0".encode_utf16().collect();
        let png_format = RegisterClipboardFormatW(name.as_ptr());
        if png_format == 0 {
            return Err(format!("RegisterClipboardFormatW failed: {}", GetLastError()));
        }
        // 分配可移动全局内存并拷入 PNG 字节。
        let handle = GlobalAlloc(GMEM_MOVEABLE, png.len());
        if handle.is_null() {
            return Err(format!("GlobalAlloc failed: {}", GetLastError()));
        }
        let ptr = GlobalLock(handle);
        if ptr.is_null() {
            return Err(format!("GlobalLock failed: {}", GetLastError()));
        }
        std::ptr::copy_nonoverlapping(png.as_ptr(), ptr as *mut u8, png.len());
        let _ = GlobalUnlock(handle);

        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return Err(format!("OpenClipboard failed: {}", GetLastError()));
        }
        let result = (|| {
            if EmptyClipboard() == 0 {
                return Err(format!("EmptyClipboard failed: {}", GetLastError()));
            }
            // 成功后 handle 所有权移交系统，不可再 GlobalFree。
            if SetClipboardData(png_format, handle).is_null() {
                return Err(format!("SetClipboardData failed: {}", GetLastError()));
            }
            Ok(())
        })();
        CloseClipboard();
        result
    }
}

/// Capture a full-resolution PNG from the device via `adb exec-out screencap -p`.
///
/// This is intentionally separate from the live WebCodecs preview: the preview
/// is downscaled for responsiveness, while this is an on-demand original-size
/// artifact. Raw device bytes are validated as PNG before being written.
/// Capture a screenshot into the given directory. AppHandle-free so it can be
/// called from both the Tauri command and the IPC server thread.
pub fn capture_screenshot_to(dir: &std::path::Path, serial: &str, copy_clipboard: bool) -> Result<ScreenshotView, String> {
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
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&path)
        .map_err(|error| format!("cannot create screenshot: {error}"))?;
    if let Err(error) = file.write_all(&output.stdout) {
        drop(file);
        let _ = fs::remove_file(&path);
        return Err(format!("cannot write screenshot: {error}"));
    }

    // 用户主动截图时把 PNG 顺手复制到剪贴板；MCP 自动化截图传 false，不动剪贴板。
    #[cfg(windows)]
    if copy_clipboard {
        if let Err(error) = copy_png_to_clipboard(&output.stdout) {
            eprintln!("screenshot: copy to clipboard failed: {error}");
        }
    }
    #[cfg(not(windows))]
    let _ = copy_clipboard;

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

#[tauri::command(async)]
pub fn device_console_capture_screenshot(
    app: tauri::AppHandle,
    serial: String,
) -> Result<ScreenshotView, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|error| format!("app data dir unavailable: {error}"))?;
    capture_screenshot_to(&dir, &serial, true)
}

/// 在系统文件管理器中打开并选中文件，方便用户定位截图保存位置。
#[tauri::command]
pub fn device_console_reveal_in_folder(path: String) -> Result<(), String> {
    #[cfg(windows)]
    {
        Command::new("explorer")
            .arg(format!("/select,{}", path))
            .spawn()
            .map_err(|error| format!("failed to reveal in folder: {error}"))?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("/usr/bin/open")
            .arg("-R")
            .arg(std::path::Path::new(&path).canonicalize().map_err(|e| e.to_string())?)
            .spawn()
            .map_err(|error| format!("failed to reveal in Finder: {error}"))?;
        Ok(())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = path;
        Err("reveal in folder is not supported on this host".to_string())
    }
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

    #[test]
    fn rapid_screenshots_have_distinct_artifact_names() {
        let names: std::collections::HashSet<_> = (0..512).map(|_| timestamp_name()).collect();
        assert_eq!(names.len(), 512);
    }
}
