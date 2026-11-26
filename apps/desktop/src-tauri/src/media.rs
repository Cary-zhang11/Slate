use std::env;
use std::ffi::OsStr;
use std::fs::File;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde::Serialize;
use tauri::WebviewWindow;
use windows_sys::Win32::Foundation::{GetLastError, HWND};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetWindowLongPtrW, SetParent, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    GWL_STYLE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_SHOW, WS_CAPTION,
    WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP,
    WS_SYSMENU, WS_THICKFRAME, WS_VISIBLE,
};

const WINDOW_TITLE: &str = "DeviceConsoleEmbeddedScrcpy";

struct ScrcpySession {
    child: Child,
}

#[derive(Default)]
pub struct ScrcpyState {
    session: Mutex<Option<ScrcpySession>>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScrcpyEmbedView {
    serial: String,
    child_hwnd: isize,
    parent_hwnd: isize,
    width: u32,
    height: u32,
}

fn trace(message: &str) {
    if let Ok(path) = env::var("DEVICE_CONSOLE_DEBUG_LOG") {
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            use std::io::Write;
            let _ = writeln!(file, "{message}");
        }
    }
}

pub(crate) fn scrcpy_exe() -> Result<PathBuf, String> {
    if let Ok(path) = env::var("DEVICE_CONSOLE_SCRCPY") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Ok(path);
        }
        return Err("DEVICE_CONSOLE_SCRCPY does not point to a file".to_string());
    }

    // 开发期回退：仓库内 evidence/local 的解包产物（git-ignored）。
    // 不能只按 CWD 相对解析——`npm run tauri dev` 的 CWD 是 apps/desktop，
    // 会静默落空成“录制不可用”。先 CWD，再沿可执行文件目录向上找。
    const RELATIVE: &str = "evidence/local/scrcpy-v5.0.1/unpacked/scrcpy-win64-v5.0.1/scrcpy.exe";
    let cwd_path = PathBuf::from(RELATIVE);
    if cwd_path.is_file() {
        return Ok(cwd_path);
    }
    if let Ok(exe) = env::current_exe() {
        // target/debug/device-console-app.exe → 向上 4 级到仓库根，
        // 逐级试凑 RELATIVE，容纳 target/debug 与 target/release 两种深度。
        let mut dir = exe.parent();
        for _ in 0..6 {
            let Some(base) = dir else { break };
            let candidate = base.join(RELATIVE);
            if candidate.is_file() {
                return Ok(candidate);
            }
            dir = base.parent();
        }
    }

    Err("scrcpy executable not found; set DEVICE_CONSOLE_SCRCPY".to_string())
}

fn stop_session(state: &ScrcpyState) -> Result<bool, String> {
    let mut guard = state
        .session
        .lock()
        .map_err(|_| "scrcpy state lock failed")?;
    let Some(mut session) = guard.take() else {
        return Ok(false);
    };
    let _ = session.child.kill();
    let _ = session.child.wait();
    Ok(true)
}

#[tauri::command]
pub fn device_console_embed_scrcpy(
    window: WebviewWindow,
    state: tauri::State<'_, ScrcpyState>,
    serial: String,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> Result<ScrcpyEmbedView, String> {
    if serial.trim().is_empty() {
        return Err("serial must not be empty".to_string());
    }
    if width == 0 || height == 0 {
        return Err("embedded viewport must have positive size".to_string());
    }
    trace(&format!(
        "embed invoked serial={serial} size={width}x{height}"
    ));

    stop_session(&state)?;

    let handle = window
        .window_handle()
        .map_err(|_| "Tauri window handle unavailable".to_string())?;
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return Err("Tauri window is not a Win32 window".to_string());
    };
    let parent_hwnd: HWND = win32.hwnd.get() as isize as HWND;
    trace(&format!("parent hwnd={:?}", win32.hwnd.get()));

    let exe = scrcpy_exe()?;
    trace(&format!("scrcpy exe={}", exe.display()));
    let stderr_path = env::var("DEVICE_CONSOLE_SCRCPY_STDERR").ok();
    let mut command = Command::new(exe);
    command
        .args([
            "-s",
            &serial,
            "--no-control",
            &format!("--window-title={WINDOW_TITLE}"),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    if stderr_path.is_some() {
        command.args(["-V", "debug"]);
    }
    match stderr_path {
        Some(path) => {
            let file = File::create(&path)
                .map_err(|error| format!("failed to create scrcpy stderr log: {error}"))?;
            command.stderr(Stdio::from(file));
        }
        None => {
            command.stderr(Stdio::null());
        }
    }
    let child = command
        .spawn()
        .map_err(|error| format!("failed to start scrcpy: {error}"))?;
    trace("scrcpy process spawned");

    let title: Vec<u16> = OsStr::new(WINDOW_TITLE)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut child_hwnd: HWND = std::ptr::null_mut();
    for _ in 0..80 {
        child_hwnd = unsafe { FindWindowW(std::ptr::null(), title.as_ptr()) };
        if !child_hwnd.is_null() {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    trace(&format!("child hwnd found={}", !child_hwnd.is_null()));
    if child_hwnd.is_null() {
        let mut session = ScrcpySession { child };
        let _ = session.child.kill();
        let _ = session.child.wait();
        return Err("scrcpy window did not appear".to_string());
    }

    let (style_result, parent_result, parent_error, pos_result, show_result) = unsafe {
        let parent = SetParent(child_hwnd, parent_hwnd);
        let parent_error = GetLastError();
        let old_style = GetWindowLongPtrW(child_hwnd, GWL_STYLE) as u32;
        let new_style = (old_style
            & !(WS_POPUP
                | WS_CAPTION
                | WS_THICKFRAME
                | WS_SYSMENU
                | WS_MAXIMIZEBOX
                | WS_MINIMIZEBOX))
            | WS_CHILD
            | WS_CLIPSIBLINGS
            | WS_CLIPCHILDREN
            | WS_VISIBLE;
        let style = SetWindowLongPtrW(child_hwnd, GWL_STYLE, new_style as isize);
        let pos = SetWindowPos(
            child_hwnd,
            std::ptr::null_mut(),
            x,
            y,
            width as i32,
            height as i32,
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW | SWP_FRAMECHANGED,
        );
        let show = ShowWindow(child_hwnd, SW_SHOW);
        (style, parent, parent_error, pos, show)
    };
    trace(&format!(
        "child hwnd={:?} style={} parentResult={:?} parentError={} pos={} show={}",
        child_hwnd, style_result, parent_result, parent_error, pos_result, show_result
    ));

    let mut guard = state
        .session
        .lock()
        .map_err(|_| "scrcpy state lock failed")?;
    *guard = Some(ScrcpySession { child });

    Ok(ScrcpyEmbedView {
        serial,
        child_hwnd: child_hwnd as isize,
        parent_hwnd: win32.hwnd.get(),
        width,
        height,
    })
}

#[tauri::command]
pub fn device_console_stop_scrcpy(state: tauri::State<'_, ScrcpyState>) -> Result<bool, String> {
    stop_session(&state)
}
