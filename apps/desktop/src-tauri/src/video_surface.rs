use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use std::ffi::c_void;
use std::io::Read;
use std::net::TcpListener;
use std::process::{Child, Command as ProcessCommand, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use device_console_host_windows::h264_decoder::H264Decoder;
use device_console_host_windows::scrcpy_protocol::{
    VideoCodec, VideoPacketHeader, PACKET_HEADER_SIZE,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde::Serialize;
use tauri::{AppHandle, Emitter, WebviewWindow};
use windows_sys::Win32::Foundation::{
    GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetPixel,
    GetWindowDC, ReleaseDC, SelectObject, SetDIBits, StretchBlt, BITMAPINFO, BITMAPINFOHEADER,
    DIB_RGB_COLORS, SRCCOPY,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, RegisterClassW, SetWindowPos,
    ShowWindow,
    WNDCLASSW, SW_SHOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
    WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_TOPMOST, WS_VISIBLE,
};

const CLASS_NAME: &str = "DeviceConsoleVideoSurface";
const ERROR_CLASS_ALREADY_EXISTS: u32 = 1410;

#[derive(Default)]
pub struct NativeSurfaceState {
    hwnd: Arc<Mutex<Option<isize>>>,
    stream: Arc<Mutex<Option<NativeStreamHandle>>>,
}

struct NativeStreamHandle {
    cancel: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeH264Packet {
    pub config: bool,
    pub key: bool,
    pub pts: i64,
    pub data: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeStreamView {
    pub serial: String,
    pub scid: String,
    pub port: u16,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeSurfaceView {
    pub hwnd: isize,
    pub parent_hwnd: isize,
    pub width: u32,
    pub height: u32,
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

fn run_adb(args: &[&str]) -> Result<std::process::Output, String> {
    ProcessCommand::new("adb")
        .args(args)
        .output()
        .map_err(|error| format!("failed to run adb: {error}"))
}

fn require_adb_success(label: &str, output: &std::process::Output) -> Result<(), String> {
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    Err(format!("{label} failed: {}", if stderr.is_empty() { "unknown error" } else { &stderr }))
}

fn paint_bgra(hwnd_value: isize, bgra: &[u8], width: u32, height: u32) {
    static PAINT_COUNT: AtomicU64 = AtomicU64::new(0);

    let hwnd = hwnd_from_isize(hwnd_value);
    let hdc = unsafe { GetWindowDC(hwnd) };
    if hdc.is_null() {
        return;
    }
    let paint_index = PAINT_COUNT.fetch_add(1, Ordering::Relaxed) + 1;

    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    unsafe { GetClientRect(hwnd, &mut rect) };
    let target_width = rect.right - rect.left;
    let target_height = rect.bottom - rect.top;

    let mut header: BITMAPINFOHEADER = unsafe { std::mem::zeroed() };
    header.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    header.biWidth = width as i32;
    header.biHeight = height as i32;
    header.biPlanes = 1;
    header.biBitCount = 32;
    header.biCompression = 0;
    header.biSizeImage = bgra.len() as u32;

    let mut info: BITMAPINFO = unsafe { std::mem::zeroed() };
    info.bmiHeader = header;

    if target_width > 0 && target_height > 0 {
        let source_dc = unsafe { CreateCompatibleDC(hdc) };
        let source_bitmap = unsafe { CreateCompatibleBitmap(hdc, width as i32, height as i32) };
        let set_ok = unsafe {
            SetDIBits(
                source_dc,
                source_bitmap,
                0,
                height,
                bgra.as_ptr() as *const c_void,
                &info,
                DIB_RGB_COLORS,
            )
        };
        let old_source = unsafe { SelectObject(source_dc, source_bitmap) };
        let stretch_ok = unsafe {
            StretchBlt(
                hdc,
                0,
                0,
                target_width,
                target_height,
                source_dc,
                0,
                0,
                width as i32,
                height as i32,
                SRCCOPY,
            )
        };

        unsafe {
            if paint_index % 30 == 1 {
                SetWindowPos(
                    hwnd,
                    (-2isize) as HWND,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
        }

        unsafe {
            SelectObject(source_dc, old_source);
            DeleteObject(source_bitmap);
            DeleteDC(source_dc);
        }

        let mut src_checksum = 0u64;
        for gy in 1..=4 {
            for gx in 1..=4 {
                let sx = width * gx / 5;
                let sy = height - 1 - height * gy / 5;
                let index = (sy as usize * width as usize + sx as usize) * 4;
                let r = bgra[index + 2] as u64;
                let g = bgra[index + 1] as u64;
                let b = bgra[index] as u64;
                src_checksum = src_checksum.wrapping_add((r << 16) | (g << 8) | b);
            }
        }

        let should_log = paint_index <= 3 || paint_index % 30 == 0;
        if should_log {
            let mem = unsafe { CreateCompatibleDC(hdc) };
            let bitmap = unsafe { CreateCompatibleBitmap(hdc, target_width, target_height) };
            let old = unsafe { SelectObject(mem, bitmap) };
            let blit_ok = unsafe {
                BitBlt(
                    mem,
                    0,
                    0,
                    target_width,
                    target_height,
                    hdc,
                    0,
                    0,
                    SRCCOPY,
                )
            };

            let mut non_black = 0u32;
            let mut invalid = 0u32;
            let mut dst_checksum = 0u64;
            for gy in 1..=4 {
                for gx in 1..=4 {
                    let x = target_width * gx / 5;
                    let y = target_height * gy / 5;
                    let raw = unsafe { GetPixel(mem, x, y) };
                    if raw == u32::MAX {
                        invalid += 1;
                        continue;
                    }
                    let color = raw & 0x00ff_ffff;
                    if color != 0 {
                        non_black += 1;
                    }
                    dst_checksum = dst_checksum.wrapping_add(color as u64);
                }
            }
            eprintln!(
                "native surface painted frame {paint_index}: src={src_checksum:#x} dst={dst_checksum:#x} nonBlack={non_black}/16 invalid={invalid}/16 setDIBits={} stretchBlt={} readbackBlit={}",
                set_ok != 0,
                stretch_ok != 0,
                blit_ok != 0
            );

            unsafe {
                SelectObject(mem, old);
                DeleteObject(bitmap);
                DeleteDC(mem);
            }
        }
    }

    unsafe { ReleaseDC(hwnd, hdc) };
}

fn stop_stream(state: &NativeSurfaceState) -> bool {
    let handle = match state.stream.lock() {
        Ok(mut guard) => guard.take(),
        Err(_) => return false,
    };
    let Some(mut handle) = handle else {
        return false;
    };
    handle.cancel.store(true, Ordering::Relaxed);
    if let Some(join) = handle.join.take() {
        let _ = join.join();
    }
    true
}

fn run_native_stream(
    app: AppHandle,
    serial: String,
    server_path: String,
    scid: String,
    port: u16,
    hwnds: Arc<Mutex<Option<isize>>>,
    listener: TcpListener,
    cancel: Arc<AtomicBool>,
) -> Result<(), String> {
    let socket_name = format!("scrcpy_{scid}");
    let remote_jar = format!("/data/local/tmp/scrcpy-v5-native-{scid}.jar");
    let server_options = format!(
        "CLASSPATH={remote_jar} app_process / com.genymobile.scrcpy.Server 5.0.1 scid={scid} log_level=debug video=true audio=false control=false send_device_meta=true send_frame_meta=true send_stream_meta=true"
    );

    let _ = run_adb(&["-s", &serial, "reverse", "--remove", &format!("localabstract:{socket_name}")]);
    let push = run_adb(&["-s", &serial, "push", &server_path, &remote_jar])?;
    require_adb_success("adb push", &push)?;
    let reverse = run_adb(&[
        "-s",
        &serial,
        "reverse",
        &format!("localabstract:{socket_name}"),
        &format!("tcp:{port}"),
    ])?;
    require_adb_success("adb reverse", &reverse)?;

    let mut server = ProcessCommand::new("adb")
        .args([
            "-s",
            &serial,
            "shell",
            &server_options,
        ])
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|error| format!("failed to start scrcpy server: {error}"))?;

    let cleanup = |server: &mut Child| {
        let _ = server.kill();
        let _ = server.wait();
        let _ = run_adb(&[
            "-s",
            &serial,
            "reverse",
            "--remove",
            &format!("localabstract:{socket_name}"),
        ]);
        let _ = run_adb(&["-s", &serial, "shell", "rm", "-f", &remote_jar]);
    };

    listener
        .set_nonblocking(true)
        .map_err(|error| format!("set_nonblocking failed: {error}"))?;
    let mut connection = None;
    while !cancel.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => {
                connection = Some(stream);
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(100));
            }
            Err(error) => {
                cleanup(&mut server);
                return Err(format!("accept failed: {error}"));
            }
        }
    }

    let Some(mut stream) = connection else {
        cleanup(&mut server);
        return Ok(());
    };
    let _ = stream.set_nonblocking(false);
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .map_err(|error| format!("set_read_timeout failed: {error}"))?;

    let mut device_meta = [0u8; 64];
    if let Err(error) = stream.read_exact(&mut device_meta) {
        cleanup(&mut server);
        return Err(format!("read device meta failed: {error}"));
    }
    let mut codec_id = [0u8; 4];
    if let Err(error) = stream.read_exact(&mut codec_id) {
        cleanup(&mut server);
        return Err(format!("read codec id failed: {error}"));
    }
    if VideoCodec::from_id(u32::from_be_bytes(codec_id)) != VideoCodec::H264 {
        cleanup(&mut server);
        return Err("native stream is not H.264".to_string());
    }

    let mut session = [0u8; PACKET_HEADER_SIZE];
    if let Err(error) = stream.read_exact(&mut session) {
        cleanup(&mut server);
        return Err(format!("read session packet failed: {error}"));
    }
    if session[0] & 0x80 == 0 {
        cleanup(&mut server);
        return Err("first packet is not a session packet".to_string());
    }
    let width = u32::from_be_bytes(session[4..8].try_into().unwrap());
    let height = u32::from_be_bytes(session[8..12].try_into().unwrap());
    eprintln!("native video stream connected: h264 {width}x{height}");
    let mut decoder: Option<H264Decoder> = None;
    let mut saw_key_frame = false;
    let mut decoded_frames = 0u64;
    let mut packet_count = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let mut header = [0u8; PACKET_HEADER_SIZE];
        if let Err(error) = stream.read_exact(&mut header) {
            if error.kind() == std::io::ErrorKind::UnexpectedEof {
                break;
            }
            cleanup(&mut server);
            return Err(format!("read packet header failed: {error}"));
        }
        if header[0] & 0x80 != 0 {
            continue;
        }
        let Some(packet) = VideoPacketHeader::parse(&header) else {
            cleanup(&mut server);
            return Err("invalid media packet header".to_string());
        };
        let mut payload = vec![0u8; packet.size as usize];
        if let Err(error) = stream.read_exact(&mut payload) {
            cleanup(&mut server);
            return Err(format!("read packet payload failed: {error}"));
        }
        packet_count += 1;
        if packet_count <= 3 || packet_count % 100 == 0 {
            eprintln!(
                "native packet {packet_count}: config={} key={} size={}",
                packet.config, packet.key_frame, packet.size
            );
        }
        let _ = app.emit(
            "native-scrcpy-packet",
            NativeH264Packet {
                config: packet.config,
                key: packet.key_frame,
                pts: packet.pts as i64,
                data: BASE64.encode(&payload),
            },
        );

        if packet.config {
            if decoder.is_none() {
                decoder = match H264Decoder::new(width, height, &payload) {
                    Ok(decoder) => Some(decoder),
                    Err(error) => {
                        cleanup(&mut server);
                        return Err(error);
                    }
                };
                eprintln!("native decoder configured with {} H.264 header bytes", payload.len());
                if let Some(decoder) = decoder.as_mut() {
                    if let Err(error) = decoder.decode(&payload) {
                        eprintln!("native config sample warning: {error}");
                    }
                }
            }
            continue;
        }
        let Some(decoder) = decoder.as_mut() else {
            continue;
        };
        if !saw_key_frame && !packet.key_frame {
            continue;
        }
        saw_key_frame = true;

        match decoder.decode(&payload) {
            Ok(Some(frame)) => {
                decoded_frames += 1;
                if decoded_frames <= 3 || decoded_frames % 30 == 0 {
                    eprintln!("native decoded frame {decoded_frames}");
                }
                if let Ok(guard) = hwnds.lock() {
                    if let Some(hwnd) = *guard {
                        paint_bgra(hwnd, &frame.to_bgra(), frame.width, frame.height);
                    }
                }
            }
            Ok(None) => {}
            Err(error) => {
                cleanup(&mut server);
                return Err(error);
            }
        }
    }

    cleanup(&mut server);
    Ok(())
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
    stop_stream(state);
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
            WS_EX_TOPMOST,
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
        SetWindowPos(
            hwnd,
            (-2isize) as HWND,
            x,
            y,
            width as i32,
            height as i32,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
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

#[tauri::command]
pub fn device_console_start_native_scrcpy(
    app: AppHandle,
    state: tauri::State<'_, NativeSurfaceState>,
    serial: String,
    server_path: String,
) -> Result<NativeStreamView, String> {
    stop_stream(&state);

    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("system clock error: {error}"))?
        .as_nanos();
    let scid = format!("{:08x}", (nanos as u32) & 0x7fff_ffff);
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|error| format!("bind local video port failed: {error}"))?;
    let port = listener
        .local_addr()
        .map_err(|error| format!("local_addr failed: {error}"))?
        .port();
    let cancel = Arc::new(AtomicBool::new(false));
    let hwnds = state.hwnd.clone();
    let stream_serial = serial.clone();
    let stream_scid = scid.clone();
    let stream_cancel = cancel.clone();
    let join = thread::spawn(move || {
        if let Err(error) = run_native_stream(
            app,
            stream_serial,
            server_path,
            stream_scid,
            port,
            hwnds,
            listener,
            stream_cancel,
        ) {
            eprintln!("native scrcpy stream stopped: {error}");
        }
    });

    let mut guard = state.stream.lock().map_err(|_| "stream state lock failed")?;
    *guard = Some(NativeStreamHandle {
        cancel,
        join: Some(join),
    });

    Ok(NativeStreamView {
        serial,
        scid,
        port,
        width: 0,
        height: 0,
    })
}

#[tauri::command]
pub fn device_console_stop_native_scrcpy(
    state: tauri::State<'_, NativeSurfaceState>,
) -> Result<bool, String> {
    Ok(stop_stream(&state))
}
