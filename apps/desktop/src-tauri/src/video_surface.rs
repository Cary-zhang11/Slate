use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use std::collections::HashSet;
use std::ffi::c_void;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command as ProcessCommand, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, TrySendError};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use device_console_host_windows::d3d11_presenter::D3d11Presenter;
use device_console_host_windows::h264_decoder::H264Decoder;
use device_console_host_windows::scrcpy_control::{
    inject_keycode, inject_text, inject_touch, set_clipboard, ACTION_DOWN, ACTION_MOVE, ACTION_UP,
    BUTTON_PRIMARY,
};
use device_console_host_windows::scrcpy_protocol::{
    VideoCodec, VideoPacketHeader, PACKET_HEADER_SIZE,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, WebviewWindow};
use windows_sys::Win32::Foundation::{GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, SetWindowPos, ShowWindow,
    HWND_TOP, SWP_NOACTIVATE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_SHOW, WNDCLASSW, WS_CHILD,
    WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_TRANSPARENT, WS_VISIBLE,
};

const CLASS_NAME: &str = "DeviceConsoleVideoSurface";
const ERROR_CLASS_ALREADY_EXISTS: u32 = 1410;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RendererMode {
    #[default]
    NativePrimary,
    WebCodecsFallback,
}

fn renderer_mode_from_env(value: Option<String>) -> RendererMode {
    match value.as_deref() {
        Some("webcodecs") | Some("webcodecs-fallback") => RendererMode::WebCodecsFallback,
        _ => RendererMode::NativePrimary,
    }
}

pub fn initialize_renderer_mode_from_env(state: &NativeSurfaceState) {
    let mode = renderer_mode_from_env(std::env::var("DEVICE_CONSOLE_RENDERER").ok());
    if let Ok(mut guard) = state.renderer_mode.lock() {
        *guard = mode;
    }
}

#[derive(Default)]
pub struct NativeSurfaceState {
    hwnd: Arc<Mutex<Option<isize>>>,
    stream: Arc<Mutex<Option<NativeStreamHandle>>>,
    control: Arc<Mutex<Option<TcpStream>>>,
    video_size: Arc<Mutex<Option<(u32, u32)>>>,
    active_touches: Arc<Mutex<HashSet<i64>>>,
    active_keys: Arc<Mutex<HashSet<i32>>>,
    renderer_mode: Arc<Mutex<RendererMode>>,
    fallback_reason: Arc<Mutex<Option<String>>>,
    presenter: Arc<Mutex<Option<D3d11Presenter>>>,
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

struct PacketMessage {
    config: bool,
    key: bool,
    pts: i64,
    data: Vec<u8>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeVideoSession {
    pub scid: String,
    pub width: u32,
    pub height: u32,
    pub codec: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeVideoStats {
    pub scid: String,
    pub width: u32,
    pub height: u32,
    pub packets: u64,
    pub config_packets: u64,
    pub key_frames: u64,
    pub bytes: u64,
    pub emitted: u64,
    pub dropped: u64,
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

/// Extended style of the native video surface.
///
/// `WS_EX_TOPMOST` must not be used here: on a child window it makes
/// `IDXGIFactory2::CreateSwapChainForHwnd` fail with `DXGI_ERROR_INVALID_CALL`
/// (0x887A0001). `WS_EX_TRANSPARENT` keeps mouse input flowing to the canvas.
fn video_surface_ex_style() -> u32 {
    WS_EX_TRANSPARENT
}

fn hwnd_from_isize(value: isize) -> HWND {
    value as *mut c_void
}

fn set_fallback_reason(state: &NativeSurfaceState, reason: Option<&str>) {
    if let Ok(mut guard) = state.fallback_reason.lock() {
        *guard = reason.map(|value| value.to_string());
    }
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
    Err(format!(
        "{label} failed: {}",
        if stderr.is_empty() {
            "unknown error"
        } else {
            &stderr
        }
    ))
}

fn stop_stream(state: &NativeSurfaceState) -> bool {
    let handle = match state.stream.lock() {
        Ok(mut guard) => guard.take(),
        Err(_) => return false,
    };
    let Some(mut handle) = handle else {
        return false;
    };
    release_control_inputs(&state.control, &state.active_touches, &state.active_keys);
    handle.cancel.store(true, Ordering::Relaxed);
    if let Some(join) = handle.join.take() {
        let _ = join.join();
    }
    true
}

fn accept_connection(
    listener: &TcpListener,
    cancel: &AtomicBool,
    timeout: Duration,
) -> Result<Option<TcpStream>, String> {
    let deadline = Instant::now() + timeout;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        match listener.accept() {
            Ok((stream, _)) => return Ok(Some(stream)),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    return Ok(None);
                }
                thread::sleep(Duration::from_millis(50));
            }
            Err(error) => return Err(format!("accept failed: {error}")),
        }
    }
}

fn send_control_bytes(control: &Arc<Mutex<Option<TcpStream>>>, bytes: &[u8]) -> Result<(), String> {
    let mut guard = control
        .lock()
        .map_err(|_| "control socket state lock failed".to_string())?;
    let stream = guard
        .as_mut()
        .ok_or_else(|| "scrcpy control socket is not connected".to_string())?;
    stream
        .write_all(bytes)
        .map_err(|error| format!("write control message failed: {error}"))
}

fn release_messages(
    active_touches: &Arc<Mutex<HashSet<i64>>>,
    active_keys: &Arc<Mutex<HashSet<i32>>>,
) -> Vec<Vec<u8>> {
    let mut messages = Vec::new();
    let pointers: Vec<i64> = match active_touches.lock() {
        Ok(mut guard) => guard.drain().collect(),
        Err(_) => Vec::new(),
    };
    for pointer_id in pointers {
        messages.push(inject_touch(ACTION_UP, pointer_id, 0, 0, 0, 0, 0, 0, 0).to_vec());
    }

    let keys: Vec<i32> = match active_keys.lock() {
        Ok(mut guard) => guard.drain().collect(),
        Err(_) => Vec::new(),
    };
    for keycode in keys {
        messages.push(inject_keycode(ACTION_UP, keycode, 0, 0).to_vec());
    }
    messages
}

fn release_control_inputs(
    control: &Arc<Mutex<Option<TcpStream>>>,
    active_touches: &Arc<Mutex<HashSet<i64>>>,
    active_keys: &Arc<Mutex<HashSet<i32>>>,
) -> usize {
    let messages = release_messages(active_touches, active_keys);
    let count = messages.len();
    for message in messages {
        let _ = send_control_bytes(control, &message);
    }
    count
}

fn run_native_stream(
    app: AppHandle,
    serial: String,
    server_path: String,
    scid: String,
    port: u16,
    control: Arc<Mutex<Option<TcpStream>>>,
    video_size: Arc<Mutex<Option<(u32, u32)>>>,
    active_touches: Arc<Mutex<HashSet<i64>>>,
    active_keys: Arc<Mutex<HashSet<i32>>>,
    renderer_mode: RendererMode,
    presenter: Arc<Mutex<Option<D3d11Presenter>>>,
    listener: TcpListener,
    cancel: Arc<AtomicBool>,
) -> Result<(), String> {
    let socket_name = format!("scrcpy_{scid}");
    let remote_jar = format!("/data/local/tmp/scrcpy-v5-native-{scid}.jar");
    let server_options = format!(
        "CLASSPATH={remote_jar} app_process / com.genymobile.scrcpy.Server 5.0.1 scid={scid} log_level=debug video=true audio=false control=true send_device_meta=true send_frame_meta=true send_stream_meta=true"
    );

    let _ = run_adb(&[
        "-s",
        &serial,
        "reverse",
        "--remove",
        &format!("localabstract:{socket_name}"),
    ]);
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
        .args(["-s", &serial, "shell", &server_options])
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|error| format!("failed to start scrcpy server: {error}"))?;

    let emitted = Arc::new(AtomicU64::new(0));
    let emitted_bytes = Arc::new(AtomicU64::new(0));
    let (packet_tx, packet_rx) = sync_channel::<PacketMessage>(24);
    let worker_app = app.clone();
    let worker_emitted = emitted.clone();
    let worker_bytes = emitted_bytes.clone();
    let worker_mode = renderer_mode;
    let mut emit_thread = Some(thread::spawn(move || {
        while let Ok(message) = packet_rx.recv() {
            if matches!(worker_mode, RendererMode::WebCodecsFallback) {
                let bytes = message.data.len() as u64;
                let _ = worker_app.emit(
                    "native-scrcpy-packet",
                    NativeH264Packet {
                        config: message.config,
                        key: message.key,
                        pts: message.pts,
                        data: BASE64.encode(&message.data),
                    },
                );
                worker_emitted.fetch_add(1, Ordering::Relaxed);
                worker_bytes.fetch_add(bytes, Ordering::Relaxed);
            }
        }
    }));
    let packet_tx = Arc::new(Mutex::new(Some(packet_tx)));
    let cleanup_tx = packet_tx.clone();
    let cleanup_control = control.clone();
    let cleanup_video_size = video_size.clone();
    let cleanup_touches = active_touches.clone();
    let cleanup_keys = active_keys.clone();

    let mut cleanup = |server: &mut Child| {
        release_control_inputs(&cleanup_control, &cleanup_touches, &cleanup_keys);
        if let Ok(mut guard) = cleanup_control.lock() {
            *guard = None;
        }
        if let Ok(mut guard) = cleanup_video_size.lock() {
            *guard = None;
        }
        if let Some(tx) = cleanup_tx.lock().ok().and_then(|mut guard| guard.take()) {
            drop(tx);
        }
        if let Some(join) = emit_thread.take() {
            let _ = join.join();
        }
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
    let control_stream = match accept_connection(&listener, &cancel, Duration::from_secs(8)) {
        Ok(Some(stream)) => stream,
        Ok(None) => {
            cleanup(&mut server);
            return Err("scrcpy control socket did not connect".to_string());
        }
        Err(error) => {
            cleanup(&mut server);
            return Err(error);
        }
    };
    let _ = control_stream.set_nodelay(true);
    if let Ok(mut guard) = control.lock() {
        *guard = Some(control_stream);
    }
    if let Ok(mut guard) = video_size.lock() {
        *guard = Some((width, height));
    }
    eprintln!("native video stream connected: h264 {width}x{height}");
    let _ = app.emit(
        "native-video-opened",
        NativeVideoSession {
            scid: scid.clone(),
            width,
            height,
            codec: "h264".to_string(),
        },
    );

    let mut packet_count = 0u64;
    let mut config_packets = 0u64;
    let mut key_frames = 0u64;
    let mut bytes = 0u64;
    let mut dropped = 0u64;
    let mut last_stats = Instant::now();
    let mut decoder: Option<H264Decoder> = None;
    let mut decoded_frames = 0u64;
    let mut presented_frames = 0u64;
    let mut dumped_deltas = 0u64;
    let dump_dir = std::path::PathBuf::from("evidence/local/h264-dump");
    if std::env::var_os("SLATE_DUMP_H264").is_some() {
        let _ = std::fs::create_dir_all(&dump_dir);
    }
    let emit_stats = |app: &AppHandle,
                      scid: &str,
                      width: u32,
                      height: u32,
                      packets: u64,
                      config_packets: u64,
                      key_frames: u64,
                      bytes: u64,
                      dropped: u64| {
        let _ = app.emit(
            "native-video-stats",
            NativeVideoStats {
                scid: scid.to_string(),
                width,
                height,
                packets,
                config_packets,
                key_frames,
                bytes,
                emitted: emitted.load(Ordering::Relaxed),
                dropped,
            },
        );
    };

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
        bytes += payload.len() as u64;
        if packet.config {
            config_packets += 1;
        }
        if packet.key_frame {
            key_frames += 1;
        }
        if packet_count <= 3 || packet_count % 100 == 0 {
            eprintln!(
                "native packet {packet_count}: config={} key={} size={} decoded={decoded_frames} presented={presented_frames}",
                packet.config, packet.key_frame, packet.size
            );
        }

        if std::env::var_os("SLATE_DUMP_H264").is_some() {
            let name = if packet.config {
                Some("config.bin".to_string())
            } else if packet.key_frame {
                Some("key.bin".to_string())
            } else if dumped_deltas < 10 {
                dumped_deltas += 1;
                Some(format!("delta-{dumped_deltas:02}.bin"))
            } else {
                None
            };
            if let Some(name) = name {
                let path = dump_dir.join(name);
                if !path.exists() {
                    let _ = std::fs::write(&path, &payload);
                }
            }
        }

        if matches!(renderer_mode, RendererMode::NativePrimary) {
            if packet.config {
                if let Some(existing) = decoder.as_mut() {
                    existing.queue_sequence_header(&payload);
                } else {
                    match H264Decoder::new(width, height, &payload) {
                        Ok(value) => decoder = Some(value),
                        Err(error) => {
                            cleanup(&mut server);
                            return Err(format!("native decoder init failed: {error}"));
                        }
                    }
                }
            } else if let Some(decoder) = decoder.as_mut() {
                match decoder.decode(&payload) {
                    Ok(Some(frame)) => {
                        decoded_frames += 1;
                        let bgra = frame.to_bgra();
                        if decoded_frames == 1 || decoded_frames % 100 == 0 {
                            eprintln!(
                                "native decoded frame {decoded_frames}: {}x{} stride={} nv12_len={} bgra_prefix={:02x?}",
                                frame.width,
                                frame.height,
                                frame.stride,
                                frame.nv12.len(),
                                &bgra[..bgra.len().min(8)]
                            );
                        }
                        let result = match presenter.lock() {
                            Ok(mut guard) => match guard.as_mut() {
                                Some(presenter) => {
                                    presenter.present_bgra(&bgra, frame.width, frame.height)
                                }
                                None => Ok(()),
                            },
                            Err(_) => Err("presenter lock failed".to_string()),
                        };
                        if let Err(error) = result {
                            cleanup(&mut server);
                            return Err(format!("native present failed: {error}"));
                        }
                        presented_frames += 1;
                        if presented_frames == 1 || presented_frames % 100 == 0 {
                            eprintln!("native presented frame {presented_frames}");
                        }
                    }
                    Ok(None) => {}
                    Err(error) => {
                        cleanup(&mut server);
                        return Err(format!("native decode failed: {error}"));
                    }
                }
            }
        }

        let message = PacketMessage {
            config: packet.config,
            key: packet.key_frame,
            pts: packet.pts as i64,
            data: payload,
        };
        let Some(sender) = packet_tx
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().cloned())
        else {
            cleanup(&mut server);
            return Err("video event queue closed".to_string());
        };
        match sender.try_send(message) {
            Ok(()) => {}
            Err(TrySendError::Full(message)) => {
                if message.config || message.key {
                    if sender.send(message).is_err() {
                        cleanup(&mut server);
                        return Err("video event worker stopped".to_string());
                    }
                } else {
                    dropped += 1;
                }
            }
            Err(TrySendError::Disconnected(_)) => {
                cleanup(&mut server);
                return Err("video event worker stopped".to_string());
            }
        }

        if last_stats.elapsed() >= Duration::from_secs(2) {
            emit_stats(
                &app,
                &scid,
                width,
                height,
                packet_count,
                config_packets,
                key_frames,
                bytes,
                dropped,
            );
            last_stats = Instant::now();
        }
    }

    emit_stats(
        &app,
        &scid,
        width,
        height,
        packet_count,
        config_packets,
        key_frames,
        bytes,
        dropped,
    );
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

/// Create the child video-surface window under `parent` and bring up its D3D11
/// presenter. On failure the partially created window is destroyed.
///
/// Returns the surface HWND as `isize` plus the live presenter.
fn create_surface_under(
    parent: HWND,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> Result<(isize, D3d11Presenter), String> {
    ensure_class()?;
    let class_name = wide(CLASS_NAME);
    let hwnd = unsafe {
        CreateWindowExW(
            video_surface_ex_style(),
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
        return Err(format!("CreateWindowExW failed: {}", unsafe {
            GetLastError()
        }));
    }
    unsafe {
        ShowWindow(hwnd, SW_SHOW);
        SetWindowPos(
            hwnd,
            HWND_TOP,
            x,
            y,
            width as i32,
            height as i32,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
    let value = hwnd as isize;
    eprintln!(
        "native surface created: hwnd={value:#x} parent={:#x} ex_style={:#x} rect=({}, {}, {}, {})",
        parent as isize,
        video_surface_ex_style(),
        x,
        y,
        width,
        height
    );
    match D3d11Presenter::new(value, width, height) {
        Ok(presenter) => {
            eprintln!("native presenter initialized: hwnd={value:#x} {width}x{height}");
            Ok((value, presenter))
        }
        Err(error) => {
            eprintln!("native presenter init failed: hwnd={value:#x} {error}");
            unsafe {
                DestroyWindow(hwnd);
            }
            Err(error)
        }
    }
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
    if let Ok(mut presenter) = state.presenter.lock() {
        *presenter = None;
    }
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
        set_fallback_reason(&state, Some("native surface size is zero"));
        return Err("surface size must be positive".to_string());
    }
    destroy_current(&state);
    if let Err(error) = ensure_class() {
        set_fallback_reason(&state, Some(&error));
        return Err(error);
    }

    let parent = match parent_hwnd(&window) {
        Ok(value) => value,
        Err(error) => {
            set_fallback_reason(&state, Some(&error));
            return Err(error);
        }
    };
    let (value, presenter) = match create_surface_under(parent, x, y, width, height) {
        Ok(result) => result,
        Err(error) => {
            set_fallback_reason(&state, Some(&error));
            return Err(error);
        }
    };
    {
        let mut presenter_guard = state
            .presenter
            .lock()
            .map_err(|_| "presenter state lock failed".to_string())?;
        *presenter_guard = Some(presenter);
    }
    let mut guard = state.hwnd.lock().map_err(|_| "surface state lock failed")?;
    *guard = Some(value);
    set_fallback_reason(&state, None);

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
    if let Ok(mut presenter) = state.presenter.lock() {
        if let Some(presenter) = presenter.as_mut() {
            presenter.resize(width, height)?;
        }
    }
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
    let stream_control = state.control.clone();
    let stream_video_size = state.video_size.clone();
    let stream_touches = state.active_touches.clone();
    let stream_keys = state.active_keys.clone();
    let stream_serial = serial.clone();
    let stream_scid = scid.clone();
    let stream_cancel = cancel.clone();
    let stream_presenter = state.presenter.clone();
    let configured_mode = state
        .renderer_mode
        .lock()
        .map(|guard| *guard)
        .unwrap_or(RendererMode::NativePrimary);
    let has_presenter = state
        .presenter
        .lock()
        .map(|guard| guard.is_some())
        .unwrap_or(false);
    let stream_mode = if configured_mode == RendererMode::NativePrimary && !has_presenter {
        if let Ok(mut reason) = state.fallback_reason.lock() {
            *reason = Some("native surface missing".to_string());
        }
        RendererMode::WebCodecsFallback
    } else {
        configured_mode
    };
    let join = thread::spawn(move || {
        if let Err(error) = run_native_stream(
            app,
            stream_serial,
            server_path,
            stream_scid,
            port,
            stream_control,
            stream_video_size,
            stream_touches,
            stream_keys,
            stream_mode,
            stream_presenter,
            listener,
            stream_cancel,
        ) {
            eprintln!("native scrcpy stream stopped: {error}");
        }
    });

    let mut guard = state
        .stream
        .lock()
        .map_err(|_| "stream state lock failed")?;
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

#[tauri::command]
pub fn device_console_native_touch(
    state: tauri::State<'_, NativeSurfaceState>,
    action: String,
    x: i32,
    y: i32,
    pointer_id: i64,
) -> Result<bool, String> {
    let (width, height) = state
        .video_size
        .lock()
        .map_err(|_| "video size state lock failed".to_string())?
        .ok_or_else(|| "video size is not available".to_string())?;
    let action_value = match action.as_str() {
        "down" => ACTION_DOWN,
        "move" => ACTION_MOVE,
        "up" => ACTION_UP,
        other => return Err(format!("unsupported touch action: {other}")),
    };
    let active = action_value != ACTION_UP;
    let message = inject_touch(
        action_value,
        pointer_id,
        x,
        y,
        width as u16,
        height as u16,
        if active { 0xffff } else { 0 },
        if action_value == ACTION_DOWN {
            BUTTON_PRIMARY
        } else {
            0
        },
        if active { BUTTON_PRIMARY } else { 0 },
    );
    send_control_bytes(&state.control, &message)?;
    let mut touches = state
        .active_touches
        .lock()
        .map_err(|_| "active touch state lock failed".to_string())?;
    match action_value {
        ACTION_DOWN => {
            touches.insert(pointer_id);
        }
        ACTION_UP => {
            touches.remove(&pointer_id);
        }
        _ => {}
    }
    Ok(true)
}

#[tauri::command]
pub fn device_console_native_key(
    state: tauri::State<'_, NativeSurfaceState>,
    action: String,
    keycode: i32,
    meta_state: i32,
) -> Result<bool, String> {
    let action_value = match action.as_str() {
        "down" => ACTION_DOWN,
        "up" => ACTION_UP,
        other => return Err(format!("unsupported key action: {other}")),
    };
    let message = inject_keycode(action_value, keycode, 0, meta_state);
    send_control_bytes(&state.control, &message)?;
    let mut keys = state
        .active_keys
        .lock()
        .map_err(|_| "active key state lock failed".to_string())?;
    match action_value {
        ACTION_DOWN => {
            keys.insert(keycode);
        }
        ACTION_UP => {
            keys.remove(&keycode);
        }
        _ => {}
    }
    Ok(true)
}

fn text_requires_paste(text: &str) -> bool {
    !text.is_ascii()
}

#[tauri::command]
pub fn device_console_native_text(
    state: tauri::State<'_, NativeSurfaceState>,
    text: String,
) -> Result<bool, String> {
    if text.is_empty() || text.len() > 300 {
        return Err("text must be 1..300 bytes".to_string());
    }
    if text_requires_paste(&text) {
        let message = set_clipboard(&text, true);
        send_control_bytes(&state.control, &message)?;
    } else {
        let message = inject_text(&text);
        send_control_bytes(&state.control, &message)?;
    }
    Ok(true)
}

#[tauri::command]
pub fn device_console_native_release_inputs(
    state: tauri::State<'_, NativeSurfaceState>,
) -> Result<usize, String> {
    Ok(release_control_inputs(
        &state.control,
        &state.active_touches,
        &state.active_keys,
    ))
}

#[tauri::command]
pub fn device_console_get_renderer_mode(
    state: tauri::State<'_, NativeSurfaceState>,
) -> Result<RendererMode, String> {
    state
        .renderer_mode
        .lock()
        .map(|guard| *guard)
        .map_err(|_| "renderer mode lock failed".to_string())
}

#[tauri::command]
pub fn device_console_set_renderer_mode(
    state: tauri::State<'_, NativeSurfaceState>,
    mode: RendererMode,
) -> Result<RendererMode, String> {
    let mut guard = state
        .renderer_mode
        .lock()
        .map_err(|_| "renderer mode lock failed".to_string())?;
    *guard = mode;
    Ok(mode)
}

#[tauri::command]
pub fn device_console_get_fallback_reason(
    state: tauri::State<'_, NativeSurfaceState>,
) -> Result<Option<String>, String> {
    state
        .fallback_reason
        .lock()
        .map(|guard| guard.clone())
        .map_err(|_| "fallback reason lock failed".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use device_console_host_windows::scrcpy_control::{
        TYPE_INJECT_KEYCODE, TYPE_INJECT_TOUCH_EVENT,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::WS_EX_TOPMOST;

    #[test]
    fn video_surface_ex_style_avoids_topmost_which_breaks_dxgi_swap_chain() {
        let style = video_surface_ex_style();
        assert_eq!(style & WS_EX_TOPMOST, 0);
        assert_ne!(style & WS_EX_TRANSPARENT, 0);
    }

    /// End-to-end check of the real surface path: build a parent window, create
    /// the child video surface under it and initialize the D3D11 presenter.
    /// This is the exact code path the app uses, so a swap-chain rejection shows
    /// up here instead of only on a physical device.
    #[test]
    fn create_surface_under_initializes_presenter_for_real_hwnd() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, ShowWindow, CS_HREDRAW,
            CS_VREDRAW, SW_SHOW, WNDCLASSW, WS_OVERLAPPEDWINDOW,
        };

        unsafe extern "system" fn test_proc(
            hwnd: HWND,
            msg: u32,
            wparam: WPARAM,
            lparam: LPARAM,
        ) -> LRESULT {
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }

        let class_name = wide("DeviceConsoleVideoSurfaceTestParent");
        let instance: HINSTANCE = unsafe { GetModuleHandleW(std::ptr::null()) };
        assert!(!instance.is_null(), "module handle unavailable");
        let class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(test_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class_name.as_ptr(),
        };
        unsafe {
            RegisterClassW(&class);
        }
        let parent = unsafe {
            CreateWindowExW(
                0,
                class_name.as_ptr(),
                std::ptr::null(),
                WS_OVERLAPPEDWINDOW as u32,
                0,
                0,
                640,
                480,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                std::ptr::null(),
            )
        };
        assert!(!parent.is_null(), "parent window creation failed");
        unsafe {
            ShowWindow(parent, SW_SHOW);
        }

        let outcome = create_surface_under(parent, 0, 0, 195, 439);
        let result = match &outcome {
            Ok((hwnd, _presenter)) => {
                unsafe {
                    DestroyWindow(hwnd_from_isize(*hwnd));
                }
                Ok(())
            }
            Err(error) => Err(error.clone()),
        };
        unsafe {
            DestroyWindow(parent);
        }
        result.expect("create_surface_under should initialize the D3D11 presenter");
    }

    #[test]
    fn release_messages_drain_active_inputs() {
        let touches = Arc::new(Mutex::new(HashSet::from([7i64])));
        let keys = Arc::new(Mutex::new(HashSet::from([4i32])));

        let messages = release_messages(&touches, &keys);

        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0][0], TYPE_INJECT_TOUCH_EVENT);
        assert_eq!(messages[0][1], ACTION_UP);
        assert_eq!(&messages[0][2..10], &7i64.to_be_bytes());
        assert_eq!(messages[1][0], TYPE_INJECT_KEYCODE);
        assert_eq!(messages[1][1], ACTION_UP);
        assert_eq!(&messages[1][2..6], &4i32.to_be_bytes());
        assert!(touches.lock().unwrap().is_empty());
        assert!(keys.lock().unwrap().is_empty());
    }

    #[test]
    fn release_messages_are_empty_when_no_active_input() {
        let touches = Arc::new(Mutex::new(HashSet::new()));
        let keys = Arc::new(Mutex::new(HashSet::new()));
        assert!(release_messages(&touches, &keys).is_empty());
    }

    #[test]
    fn release_control_inputs_returns_generated_message_count() {
        let control = Arc::new(Mutex::new(None));
        let touches = Arc::new(Mutex::new(HashSet::from([7i64])));
        let keys = Arc::new(Mutex::new(HashSet::from([4i32])));

        let count = release_control_inputs(&control, &touches, &keys);

        assert_eq!(count, 2);
        assert!(touches.lock().unwrap().is_empty());
        assert!(keys.lock().unwrap().is_empty());
    }

    #[test]
    fn non_ascii_text_requires_paste() {
        assert!(text_requires_paste("测试文本"));
        assert!(!text_requires_paste("Slate text probe"));
    }

    #[test]
    fn renderer_mode_from_env_defaults_to_native() {
        assert_eq!(renderer_mode_from_env(None), RendererMode::NativePrimary);
        assert_eq!(
            renderer_mode_from_env(Some("webcodecs".to_string())),
            RendererMode::WebCodecsFallback
        );
        assert_eq!(
            renderer_mode_from_env(Some("native".to_string())),
            RendererMode::NativePrimary
        );
    }
}
