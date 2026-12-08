use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(windows)]
use std::os::windows::process::CommandExt;

use serde::{Deserialize, Serialize};
use tauri::Manager;

pub(crate) const MAX_PNG_BYTES: usize = 64 * 1024 * 1024;

/// Validate the actual frame and end of stream, not only its dimensions.
pub(crate) fn validate_png(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() > MAX_PNG_BYTES {
        return None;
    }
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_limits(png::Limits { bytes: MAX_PNG_BYTES });
    let mut reader = decoder.read_info().ok()?;
    let (width, height) = reader.info().size();
    // Cap total work while accepting large displays (including 8K RGBA)
    // without allocating their full decompressed frame.
    if u64::from(width) * u64::from(height) > 64 * 1024 * 1024 {
        return None;
    }
    while reader.next_interlaced_row().ok()?.is_some() {}
    reader.finish().ok()?;
    Some((width, height))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenshotView {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    /// None for capture callers that did not ask to alter the clipboard.
    pub clipboard_copied: Option<bool>,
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
fn copy_png_to_clipboard(app: &tauri::AppHandle, png: &[u8]) -> Result<(), String> {
    use windows_sys::Win32::Foundation::{GetLastError, GlobalFree};
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

    let window = app.get_webview_window("main").ok_or("主窗口不可用")?;
    let owner = window.hwnd().map_err(|error| error.to_string())?.0;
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
            let error = GetLastError();
            let _ = GlobalFree(handle);
            return Err(format!("GlobalLock failed: {error}"));
        }
        std::ptr::copy_nonoverlapping(png.as_ptr(), ptr as *mut u8, png.len());
        let _ = GlobalUnlock(handle);

        if OpenClipboard(owner) == 0 {
            let error = GetLastError();
            let _ = GlobalFree(handle);
            return Err(format!("OpenClipboard failed: {error}"));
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
        if result.is_err() {
            let _ = GlobalFree(handle);
        }
        result
    }
}

#[cfg(not(windows))]
fn copy_png_to_clipboard(_app: &tauri::AppHandle, _png: &[u8]) -> Result<(), String> {
    Err("当前平台不支持复制截图".into())
}

/// Capture a full-resolution PNG from the device via `adb exec-out screencap -p`.
///
/// This is intentionally separate from the live WebCodecs preview: the preview
/// is downscaled for responsiveness, while this is an on-demand original-size
/// artifact. Raw device bytes are validated as PNG before being written.
/// Capture a screenshot into the given directory. AppHandle-free so it can be
/// called from both the Tauri command and the IPC server thread.
pub fn capture_screenshot_to(dir: &Path, serial: &str) -> Result<ScreenshotView, String> {
    capture_png(dir, serial).map(|(view, _)| view)
}

fn capture_png(dir: &Path, serial: &str) -> Result<(ScreenshotView, Vec<u8>), String> {
    validate_serial(serial)?;
    let output = adb_command()
        .args(["-s", serial, "exec-out", "screencap", "-p"])
        .output()
        .map_err(|error| format!("failed to run screencap: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("screencap failed: {}", stderr.trim()));
    }
    let (width, height) = validate_png(&output.stdout)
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

    let bytes = output.stdout.len() as u64;
    eprintln!(
        "screenshot: serial={serial} {}x{} bytes={bytes} path={}",
        width,
        height,
        path.display()
    );
    Ok((ScreenshotView {
        path: path.to_string_lossy().to_string(),
        width,
        height,
        bytes,
        clipboard_copied: None,
    }, output.stdout))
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
    let (mut view, bytes) = capture_png(&dir, &serial)?;
    view.clipboard_copied = Some(copy_png_to_clipboard(&app, &bytes).is_ok());
    Ok(view)
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum SavedMediaKind {
    Screenshot,
    Recording,
}

fn resolve_saved_media(dir: &Path, path: &Path, kind: SavedMediaKind) -> Result<(PathBuf, PathBuf), String> {
    let (folder, extension) = match kind {
        SavedMediaKind::Screenshot => ("screenshots", "png"),
        SavedMediaKind::Recording => ("recordings", "mp4"),
    };
    let root = dir.join(folder);
    let app_path = dir.canonicalize().map_err(|_| "找不到应用数据目录")?;
    let folder_path = root.canonicalize().map_err(|_| "找不到媒体目录")?;
    let candidate = path.canonicalize().map_err(|_| "找不到保存的文件")?;
    if folder_path != app_path.join(folder)
        || !candidate.is_file() || candidate.parent() != Some(folder_path.as_path())
        || candidate.extension().and_then(|ext| ext.to_str()) != Some(extension)
    {
        return Err("只允许操作当前应用保存的媒体文件".into());
    }
    let shell_path = root.join(candidate.file_name().ok_or("媒体文件名无效")?);
    Ok((candidate, shell_path))
}

#[tauri::command(async)]
pub(crate) fn device_console_retry_screenshot_copy(app: tauri::AppHandle, path: String) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::io::Read;
        use std::os::windows::{ffi::OsStringExt, io::AsRawHandle};
        use windows_sys::Win32::Storage::FileSystem::GetFinalPathNameByHandleW;
        let dir = app.path().app_data_dir().map_err(|error| error.to_string())?;
        let (checked, _) = resolve_saved_media(&dir, Path::new(&path), SavedMediaKind::Screenshot)?;
        let file = fs::File::open(&checked).map_err(|error| error.to_string())?;
        // Recheck the resolved path of the exact handle used to read the image.
        let mut final_path = vec![0u16; 32768];
        let len = unsafe {
            GetFinalPathNameByHandleW(file.as_raw_handle(), final_path.as_mut_ptr(), final_path.len() as u32, 0)
        } as usize;
        if len == 0 || len >= final_path.len() ||
            PathBuf::from(std::ffi::OsString::from_wide(&final_path[..len])) != checked
        {
            return Err("已保存的截图位置发生变化".into());
        }
        let mut bytes = Vec::new();
        file.take(MAX_PNG_BYTES as u64 + 1).read_to_end(&mut bytes).map_err(|error| error.to_string())?;
        if validate_png(&bytes).is_none() {
            return Err("已保存的截图无效或过大".into());
        }
        copy_png_to_clipboard(&app, &bytes)
    }
    #[cfg(not(windows))]
    {
        let _ = (app, path);
        Err("当前平台不支持复制截图".into())
    }
}

#[tauri::command(async)]
pub(crate) fn device_console_show_saved_media(
    app: tauri::AppHandle, path: String, kind: SavedMediaKind, reveal: bool,
) -> Result<(), String> {
    let dir = app.path().app_data_dir().map_err(|error| error.to_string())?;
    let (_, checked) = resolve_saved_media(&dir, Path::new(&path), kind)?;
    if reveal {
        return device_console_reveal_in_folder(checked.to_string_lossy().into_owned());
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
        let path: Vec<u16> = checked.as_os_str().encode_wide().chain([0]).collect();
        let result = unsafe {
            ShellExecuteW(std::ptr::null_mut(), std::ptr::null(), path.as_ptr(),
                std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL)
        };
        if result as isize <= 32 {
            return Err("无法使用默认应用打开文件".into());
        }
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("/usr/bin/open").arg(checked).spawn().map(|_| ())
            .map_err(|error| format!("无法打开文件：{error}"))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = checked;
        Err("当前平台不支持打开文件".into())
    }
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

    #[test]
    fn screenshot_validation_rejects_truncated_or_corrupt_pngs() {
        let mut bytes = Vec::new();
        png::Encoder::new(&mut bytes, 1, 1).write_header().unwrap().write_image_data(&[0]).unwrap();
        assert_eq!(validate_png(&bytes), Some((1, 1)));
        assert!(validate_png(&bytes[..24]).is_none());
        assert!(validate_png(&bytes[..bytes.len() - 12]).is_none());
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        assert!(validate_png(&bytes).is_none());
    }

    #[test]
    fn media_actions_accept_only_app_artifacts_of_the_expected_kind() {
        let dir = std::env::temp_dir().join(timestamp_name());
        let screenshots = dir.join("screenshots");
        fs::create_dir_all(&screenshots).unwrap();
        let png = screenshots.join(timestamp_name());
        fs::write(&png, b"image").unwrap();
        let outside = dir.join("outside.png");
        fs::write(&outside, b"outside").unwrap();
        assert!(resolve_saved_media(&dir, &png, SavedMediaKind::Screenshot).is_ok());
        assert!(resolve_saved_media(&dir, &png, SavedMediaKind::Recording).is_err());
        assert!(resolve_saved_media(&dir, &outside, SavedMediaKind::Screenshot).is_err());
        fs::remove_file(png).unwrap();
        fs::remove_file(outside).unwrap();
        fs::remove_dir(screenshots).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
