use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde::Serialize;
use tauri::WebviewWindow;
use windows_sys::Win32::Foundation::{GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, SetWindowPos, ShowWindow,
    WNDCLASSW, SW_SHOW, SWP_NOACTIVATE, SWP_NOZORDER, SWP_SHOWWINDOW, WS_CHILD, WS_CLIPCHILDREN,
    WS_CLIPSIBLINGS, WS_VISIBLE,
};

const CLASS_NAME: &str = "DeviceConsoleVideoSurface";
const ERROR_CLASS_ALREADY_EXISTS: u32 = 1410;

#[derive(Default)]
pub struct NativeSurfaceState {
    hwnd: Mutex<Option<isize>>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeSurfaceView {
    hwnd: isize,
    parent_hwnd: isize,
    width: u32,
    height: u32,
}

unsafe extern "system" fn surface_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, message, wparam, lparam)
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn hwnd_from_isize(value: isize) -> HWND {
    value as *mut c_void
}

fn ensure_class() -> Result<(), String> {
    static RESULT: OnceLock<Result<(), String>> = OnceLock::new();
    RESULT
        .get_or_init(|| unsafe {
            let name = wide(CLASS_NAME);
            let instance: HINSTANCE = GetModuleHandleW(std::ptr::null());
            if instance.is_null() {
                return Err("failed to get module handle".to_string());
            }
            let class = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(surface_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: instance,
                hIcon: std::ptr::null_mut(),
                hCursor: std::ptr::null_mut(),
                hbrBackground: std::ptr::null_mut(),
                lpszMenuName: std::ptr::null(),
                lpszClassName: name.as_ptr(),
            };
            let atom = RegisterClassW(&class);
            if atom == 0 {
                let error = GetLastError();
                if error != ERROR_CLASS_ALREADY_EXISTS {
                    return Err(format!("RegisterClassW failed: {error}"));
                }
            }
            Ok(())
        })
        .clone()
}

fn parent_hwnd(window: &WebviewWindow) -> Result<HWND, String> {
    let handle = window
        .window_handle()
        .map_err(|_| "Tauri window handle unavailable".to_string())?;
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return Err("Tauri window is not a Win32 window".to_string());
    };
    Ok(win32.hwnd.get() as isize as HWND)
}

fn destroy_current(state: &NativeSurfaceState) -> bool {
    let mut guard = match state.hwnd.lock() {
        Ok(guard) => guard,
        Err(_) => return false,
    };
    let Some(value) = guard.take() else {
        return false;
    };
    unsafe {
        DestroyWindow(hwnd_from_isize(value));
    }
    true
}

#[tauri::command]
pub fn device_console_create_video_surface(
    window: WebviewWindow,
    state: tauri::State<'_, NativeSurfaceState>,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> Result<NativeSurfaceView, String> {
    if width == 0 || height == 0 {
        return Err("surface size must be positive".to_string());
    }
    destroy_current(&state);
    ensure_class()?;

    let parent = parent_hwnd(&window)?;
    let class_name = wide(CLASS_NAME);
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            std::ptr::null(),
            (WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WS_CLIPCHILDREN) as u32,
            x,
            y,
            width as i32,
            height as i32,
            parent,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        return Err(format!("CreateWindowExW failed: {}", unsafe { GetLastError() }));
    }
    unsafe {
        ShowWindow(hwnd, SW_SHOW);
    }

    let value = hwnd as isize;
    let mut guard = state.hwnd.lock().map_err(|_| "surface state lock failed")?;
    *guard = Some(value);

    Ok(NativeSurfaceView {
        hwnd: value,
        parent_hwnd: parent as isize,
        width,
        height,
    })
}

#[tauri::command]
pub fn device_console_resize_video_surface(
    state: tauri::State<'_, NativeSurfaceState>,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> Result<bool, String> {
    if width == 0 || height == 0 {
        return Err("surface size must be positive".to_string());
    }
    let guard = state.hwnd.lock().map_err(|_| "surface state lock failed")?;
    let Some(value) = *guard else {
        return Ok(false);
    };
    let ok = unsafe {
        SetWindowPos(
            hwnd_from_isize(value),
            std::ptr::null_mut(),
            x,
            y,
            width as i32,
            height as i32,
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW,
        )
    };
    Ok(ok != 0)
}

#[tauri::command]
pub fn device_console_destroy_video_surface(
    state: tauri::State<'_, NativeSurfaceState>,
) -> Result<bool, String> {
    Ok(destroy_current(&state))
}
