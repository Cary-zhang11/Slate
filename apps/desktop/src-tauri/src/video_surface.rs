use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use std::collections::{HashSet, VecDeque};
use std::ffi::c_void;
use std::fs::File;
use std::io::{self, Read, Seek, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::os::windows::fs::OpenOptionsExt;
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command as ProcessCommand, ExitStatus, Output, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, LockResult, Mutex, MutexGuard, OnceLock, Weak};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::video_packet_queue::{self, Limits as VideoQueueLimits, Packet as PacketMessage};
use crate::video_profile::{effective_video_profile, VideoProfile};
use device_console_host_windows::d3d11_presenter::D3d11Presenter;
use device_console_host_windows::gpu_video::VideoCom;
use device_console_host_windows::h264_decoder::{DecodedFrame, H264Decoder};
use device_console_host_windows::presenter::{PresenterKind, VideoPresenter};
use device_console_host_windows::scrcpy_control::{
    collapse_panels, expand_notification_panel, expand_settings_panel, get_clipboard,
    inject_keycode, inject_scroll, inject_text, inject_touch, rotate_device, set_clipboard,
    set_screen_power_mode, ACTION_DOWN, ACTION_MOVE, ACTION_UP, BUTTON_NONE, BUTTON_PRIMARY,
    COPY_KEY_COPY,
};
use device_console_host_windows::scrcpy_protocol::{
    VideoCodec, VideoPacketHeader, VideoSessionPacket, PACKET_HEADER_SIZE,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};
use windows_sys::Win32::Foundation::{
    GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_DELETE_ON_CLOSE;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetCapture, ReleaseCapture, SetCapture, VK_LBUTTON, VK_RBUTTON,
};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetCursorPos, GetWindowRect,
    LoadCursorW,
    RegisterClassW, SetCursor, SetWindowPos, ShowWindow, IDC_ARROW, SWP_HIDEWINDOW, SWP_NOACTIVATE,
    SWP_NOZORDER, SWP_SHOWWINDOW, SW_SHOW, WNDCLASSW, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN,
    WM_MOUSEMOVE, WM_MOVE, WM_RBUTTONDOWN, WM_SETCURSOR, WM_SHOWWINDOW, WM_SIZE, WM_SIZING,
    WM_WINDOWPOSCHANGED, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_NOACTIVATE, WS_POPUP, WS_VISIBLE,
};

const CLASS_NAME: &str = "DeviceConsoleVideoSurface";
const ERROR_CLASS_ALREADY_EXISTS: u32 = 1410;
const SURFACE_SUBCLASS_ID: usize = 0x534C4154; // "SLAT"
const SCRCPY_CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
const VIDEO_READ_POLL: Duration = Duration::from_millis(500);

// WM_SIZING 的 wparam：被拖动的边/角（windows-sys 未导出，按 winuser.h 定义）。
const WMSZ_LEFT: usize = 1;
const WMSZ_RIGHT: usize = 2;
const WMSZ_TOP: usize = 3;
const WMSZ_TOPLEFT: usize = 4;
const WMSZ_TOPRIGHT: usize = 5;
const WMSZ_BOTTOM: usize = 6;
const WMSZ_BOTTOMLEFT: usize = 7;
const WMSZ_BOTTOMRIGHT: usize = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RendererMode {
    #[default]
    NativePrimary,
    /// 原生视频挂进主窗 DirectComposition 合成树（ADR 0004）。
    /// 由 `DEVICE_CONSOLE_RENDERER=composition` 显式开启，失败回落 popup。
    NativeComposition,
    WebCodecsFallback,
}

fn renderer_mode_from_env(value: Option<String>) -> RendererMode {
    match value.as_deref() {
        Some("composition") => RendererMode::NativeComposition,
        Some("web") | Some("webcodecs") | Some("webcodecs-fallback") => {
            RendererMode::WebCodecsFallback
        }
        _ => RendererMode::NativePrimary,
    }
}

/// 设置面板选择的持久化文件。启动早期（run() 开头）还没有 AppHandle，
/// 所以用用户目录下的小文件；环境变量保留为开发/测试入口。
fn renderer_preference_path() -> PathBuf {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    home.join(".slate-renderer-mode")
}

fn renderer_preference() -> Option<String> {
    let value = std::fs::read_to_string(renderer_preference_path())
        .ok()?
        .trim()
        .to_ascii_lowercase();
    matches!(value.as_str(), "web" | "composition").then_some(value)
}

/// 设置面板选择优先于环境变量；没有设置文件时仍可用环境变量启动。
fn effective_renderer_value() -> Option<String> {
    renderer_preference().or_else(|| std::env::var("DEVICE_CONSOLE_RENDERER").ok())
}

/// 原生视频管线（H.264 解码 + presenter 直呈）：popup 与合成两种落点共用。
fn uses_native_pipeline(mode: RendererMode) -> bool {
    matches!(
        mode,
        RendererMode::NativePrimary | RendererMode::NativeComposition
    )
}

/// `DEVICE_CONSOLE_RENDERER=composition`：主窗 WebView2 走 DirectComposition 合成
/// （ADR 0004）。只在进程启动时生效，必须早于任何 webview 创建。
pub fn composition_requested(value: Option<&str>) -> bool {
    value == Some("composition")
}

/// 在 `run()` 开头调用：按环境变量打开合成模式，wry 创建主窗 webview 时惰性建树。
pub fn enable_composition_from_env() -> bool {
    let requested = composition_requested(effective_renderer_value().as_deref());
    if requested {
        composition_shared::enable();
    }
    requested
}

pub fn initialize_renderer_mode_from_env(state: &NativeSurfaceState) {
    let value = effective_renderer_value();
    let mode = renderer_mode_from_env(value.clone());
    diag_log(&format!("RENDERER init from {value:?} -> {mode:?}"));
    if let Ok(mut guard) = state.renderer_mode.lock() {
        *guard = mode;
    }
    // setup() 运行在主线程：记录主线程身份，供窗口操作的线程归属判断。
    let _ = MAIN_THREAD.set(std::thread::current().id());
}

/// 主线程 ID。窗口操作（CreateWindowExW/DestroyWindow/SetWindowSubclass）必须
/// 在主线程执行：覆盖层的命中测试应答（HTTRANSPARENT）只有与主窗同线程才有
/// 穿透语义，且窗口消息需要主线程的消息泵——在 tokio 工作线程上建窗会让
/// 桌面输入路由卡在等待应答上（表现为整个应用界面卡顿、点击无响应）。
static MAIN_THREAD: OnceLock<std::thread::ThreadId> = OnceLock::new();

fn on_main_thread() -> bool {
    MAIN_THREAD.get() == Some(&std::thread::current().id())
}

/// 在主线程上执行闭包并同步等结果；已在主线程时直接调用（gate autorun 路径）。
fn run_on_ui_thread<R: Send + 'static>(
    app: &AppHandle,
    f: impl FnOnce() -> R + Send + 'static,
) -> Result<R, String> {
    if on_main_thread() {
        return Ok(f());
    }
    let (tx, rx) = std::sync::mpsc::channel::<R>();
    app.run_on_main_thread(move || {
        let _ = tx.send(f());
    })
    .map_err(|error| format!("dispatch to main thread failed: {error}"))?;
    rx.recv()
        .map_err(|_| "main thread dropped the response".to_string())
}

#[derive(Default)]
pub struct NativeSurfaceState {
    hwnd: Arc<Mutex<Option<isize>>>,
    /// 用于把窗口操作 marshal 回主线程（首次 create 时写入）。
    app: Mutex<Option<AppHandle>>,
    sessions: Arc<NativeSessions>,
    renderer_mode: Arc<Mutex<RendererMode>>,
    fallback_reason: Arc<Mutex<Option<String>>>,
    presenter: PresenterSlot,
}

type PresenterSlot = Arc<Mutex<Option<Box<dyn VideoPresenter>>>>;

#[derive(Default)]
struct NativeSessions(Mutex<SessionLifecycle>);

#[derive(Default)]
struct SessionLifecycle {
    current: Option<Arc<NativeStreamHandle>>,
    pending: Option<PendingSession>,
    worker_running: bool,
}

struct PendingSession {
    handle: Arc<NativeStreamHandle>,
    run: Box<dyn FnOnce() + Send>,
}

impl NativeSessions {
    fn current(&self) -> Option<Arc<NativeStreamHandle>> {
        self.0.lock().ok().and_then(|state| state.current.clone())
    }

    fn current_for_input(
        &self,
        expected: Option<&str>,
    ) -> Result<Option<Arc<NativeStreamHandle>>, String> {
        let state = self.0.lock().map_err(|_| "stream state lock failed")?;
        let current = state.current.as_ref();
        if expected.is_some_and(|id| !current.is_some_and(|session| session.id.request_id == id)) {
            return Err("native mirror request is no longer current".into());
        }
        Ok(current.cloned())
    }

    fn video_size(&self) -> Option<(u32, u32)> {
        self.current()?.video_size()
    }

    fn start(
        self: &Arc<Self>,
        handle: Arc<NativeStreamHandle>,
        run: impl FnOnce() + Send + 'static,
    ) -> Result<(), String> {
        let mut state = self.0.lock().map_err(|_| "stream state lock failed")?;
        if !state.worker_running {
            let sessions = self.clone();
            thread::Builder::new()
                .name("native-mirror".into())
                .spawn(move || sessions.run_pending())
                .map_err(|error| format!("start native mirror worker: {error}"))?;
            state.worker_running = true;
        }
        let old = state.current.replace(handle.clone());
        if let Some(old) = &old {
            old.cancel.store(true, Ordering::Release);
        }
        let discarded = state.pending.replace(PendingSession {
            handle,
            run: Box::new(run),
        });
        drop(state);
        if let Some(old) = old {
            old.control.close(); // Wake an idle writer to release its delivered input.
        }
        drop(discarded);
        Ok(())
    }

    fn stop(&self, request_id: Option<&str>) -> bool {
        let Ok(mut state) = self.0.lock() else {
            return false;
        };
        let Some(current) = state.current.take_if(|session| {
            request_id.is_none_or(|id| id == session.id.request_id)
        }) else {
            return false;
        };
        current.cancel.store(true, Ordering::Release);
        let discarded = state.pending.take();
        drop(state);
        current.control.close();
        drop(discarded);
        true
    }

    fn run_pending(&self) {
        loop {
            let pending = {
                let Ok(mut state) = self.0.lock() else {
                    return;
                };
                let Some(pending) = state.pending.take() else {
                    state.worker_running = false;
                    return;
                };
                pending
            };
            let PendingSession { handle, run } = pending;
            // A run is not finished until its socket, renderer threads, and device cleanup
            // have all exited. Never wait for any of that while holding the publication lock.
            if !handle.is_cancelled()
                && std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).is_err()
            {
                diag_log(&format!(
                    "native mirror worker panicked: scid={}",
                    handle.id.scid
                ));
            }
            if let Ok(mut state) = self.0.lock() {
                if state
                    .current
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(current, &handle))
                {
                    state.current = None;
                }
            }
        }
    }
}

struct NativeStreamHandle {
    id: NativeSessionId,
    serial: String,
    input_token: String,
    input_epoch: AtomicU64,
    cancel: AtomicBool,
    native_frame_presented: AtomicBool,
    control: crate::mirror_control_queue::ControlQueue<SessionControl>,
    video_size: Mutex<Option<(u32, u32)>>,
    ui_presenter_wait: RecentMillis,
    web_reader: OnceLock<Arc<video_packet_queue::Receiver>>,
    web_read_cursor: video_packet_queue::ReadCursor,
    web_delivered: AtomicU64,
    web_queue_delay: RecentMillis,
    video_profile: VideoProfile,
}

impl NativeStreamHandle {
    fn new(request_id: String, scid: String, serial: String, video_profile: VideoProfile) -> Self {
        static NEXT_INPUT_TOKEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let generation = NEXT_INPUT_TOKEN.fetch_add(1, Ordering::Relaxed);
        Self {
            id: NativeSessionId { request_id, scid },
            serial,
            input_token: format!("{}:{generation}", device_console_mcp_bridge::ipc::generate_token()),
            input_epoch: AtomicU64::new(0),
            cancel: AtomicBool::new(false),
            native_frame_presented: AtomicBool::new(false),
            control: Default::default(),
            video_size: Mutex::default(),
            ui_presenter_wait: RecentMillis::default(),
            web_reader: OnceLock::new(),
            web_read_cursor: video_packet_queue::ReadCursor::default(),
            web_delivered: AtomicU64::new(0),
            web_queue_delay: RecentMillis::default(),
            video_profile,
        }
    }

    fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }

    fn geometry_token(&self, epoch: u64) -> String {
        format!("{}:{epoch}", self.input_token)
    }

    fn matches_geometry(&self, size: (u32, u32), epoch: u64) -> bool {
        self.video_size() == Some(size) && self.input_epoch.load(Ordering::Acquire) == epoch
    }

    fn video_size(&self) -> Option<(u32, u32)> {
        let size = self.video_size.lock().ok().and_then(|size| *size);
        if self.is_cancelled() {
            None
        } else {
            size
        }
    }

    fn with_control<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&mut SessionControl) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        if self.is_cancelled() {
            return Err("native mirror session stopped".into());
        }
        self.control.request(operation)
    }

    fn post_control(
        &self,
        move_pointer: Option<i64>,
        operation: impl FnOnce(&mut SessionControl) -> Result<(), String> + Send + 'static,
    ) -> Result<(), String> {
        if self.is_cancelled() {
            return Err("native mirror session stopped".into());
        }
        self.control.post(move_pointer, move |control| {
            // Write failures mark the socket disconnected; the writer then
            // reports the failure for this request ID, even for popup input.
            let _ = operation(control);
        })
    }

    fn run_control_writer(&self, stream: TcpStream, _size: (u32, u32)) -> Result<(), String> {
        let mut control = SessionControl {
            stream: Some(stream),
            ..Default::default()
        };
        let result = self
            .control
            .run(&mut control, &self.cancel, |state| state.stream.is_some());
        let _ = control.release_inputs(false);
        result
    }

    fn dispatch_control(
        &self,
        wait_for_write: bool,
        move_pointer: Option<i64>,
        operation: impl FnOnce(&mut SessionControl) -> Result<(), String> + Send + 'static,
    ) -> Result<bool, String> {
        if wait_for_write {
            self.with_control(operation)?;
        } else {
            self.post_control(move_pointer, operation)?;
        }
        Ok(true)
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct NativeSessionId {
    request_id: String,
    scid: String,
}

#[derive(Clone, Serialize)]
struct NativeVideoError<'a> {
    #[serde(flatten)]
    id: NativeSessionId,
    message: &'a str,
}

#[derive(Clone, Serialize)]
struct NativeClipboard<'a> {
    #[serde(flatten)]
    id: NativeSessionId,
    text: &'a str,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct NativeVideoFocus {
    #[serde(flatten)]
    id: NativeSessionId,
    occurred_at_ms: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeH264Packet {
    #[serde(flatten)]
    id: NativeSessionId,
    pub config: bool,
    pub key: bool,
    pub pts: i64,
    pub data: String,
}

const MAX_VIDEO_PAYLOAD: usize = 16 * 1024 * 1024;
const VIDEO_QUEUE_LIMITS: VideoQueueLimits = VideoQueueLimits {
    packets: 32,
    bytes: 24 * 1024 * 1024,
    age: Duration::from_millis(120),
};

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeVideoSession {
    #[serde(flatten)]
    id: NativeSessionId,
    pub width: u32,
    pub height: u32,
    pub codec: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeVideoStats {
    #[serde(flatten)]
    id: NativeSessionId,
    pub width: u32,
    pub height: u32,
    pub packets: u64,
    pub config_packets: u64,
    pub key_frames: u64,
    pub bytes: u64,
    pub emitted: u64,
    pub queue_full: u64, // Compatibility alias for host_queue_resyncs.
    /// 相邻两包"读完 payload"的间隔 p95（毫秒）。反映 socket/编码器侧的出帧抖动，
    /// 是我们这一侧管线之前的第一段。
    pub read_p95_ms: f64,
    /// 每包 `app.emit` 调用平均耗时（毫秒）。反映 JSON + base64 序列化与投递开销，
    /// 是 Rust→JS 这一段。
    pub emit_avg_ms: f64,
    pub render_frame_interval_p95_ms: f64,
    pub decoder_queue_delay_p95_ms: f64,
    pub ui_presenter_lock_wait_p95_ms: f64,
    pub host_queue_resyncs: u64,
    pub host_video_queue_p95_ms: f64,
    pub native_decode_work_p95_ms: f64,
    pub native_present_work_p95_ms: f64,
    /// Path of the last submitted native frame; absent before first frame and in Web mode.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decoder_path: Option<&'static str>,
    pub control_queue_p95_ms: f64,
    pub control_job_p95_ms: f64,
    /// 本统计窗口内每秒读到的包数，用于和 JS 侧 `包/秒` 对照判断是否有积压。
    pub read_per_sec: f64,
}

/// 取样本的 p95（毫秒）。会就地排序，调用方传入的必须是临时副本。
fn p95_of(samples: &mut [f64]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let index = (samples.len() as f64 * 0.95).floor() as usize;
    samples[index.min(samples.len() - 1)]
}

#[derive(Default)]
struct RecentMillis(Mutex<VecDeque<f64>>);

impl RecentMillis {
    fn record(&self, duration: Duration) {
        const LIMIT: usize = 256;
        if let Ok(mut samples) = self.0.try_lock() {
            if samples.len() == LIMIT {
                samples.pop_front();
            }
            samples.push_back(duration.as_secs_f64() * 1000.0);
        }
    }

    fn take_p95(&self) -> f64 {
        let mut samples = self
            .0
            .lock()
            .map(|mut samples| samples.drain(..).collect::<Vec<_>>())
            .unwrap_or_default();
        p95_of(&mut samples)
    }
}

const NATIVE_CPU_NV12: &str = "cpu-nv12";
const NATIVE_GPU_D3D11: &str = "gpu-d3d11";

#[derive(Default)]
struct NativePresentation {
    frames: AtomicU64,
    intervals: RecentMillis,
    state: Mutex<NativePresentationState>,
}

#[derive(Default)]
struct NativePresentationState {
    first_frame_at: Option<Instant>,
    last_frame_at: Option<Instant>,
    stable_reported: bool,
    decoder_path: Option<&'static str>,
}

impl NativePresentation {
    fn decoder_path(&self) -> Option<&'static str> {
        self.state.lock().ok().and_then(|state| state.decoder_path)
    }

    fn record(&self, app: &AppHandle, session: &NativeStreamHandle, path: &'static str) {
        let now = Instant::now();
        self.frames.fetch_add(1, Ordering::Relaxed);
        let (event, changed) = {
            let Ok(mut state) = self.state.lock() else { return };
            if let Some(previous) = state.last_frame_at.replace(now) {
                self.intervals.record(now.duration_since(previous));
            }
            let changed = state.decoder_path.replace(path) != Some(path);
            let event = if let Some(first) = state.first_frame_at {
                // Match WebCodecs: require another submitted frame after the grace period.
                if !state.stable_reported && now.duration_since(first) >= Duration::from_secs(8) {
                    state.stable_reported = true;
                    Some("native-video-playback-stable")
                } else {
                    None
                }
            } else {
                state.first_frame_at = Some(now);
                Some("native-video-first-frame")
            };
            (event, changed)
        };
        if changed {
            diag_log(&format!("NATIVE presented decoder_path={path}"));
        }
        if let Some(event) = event.filter(|_| !session.is_cancelled()) {
            // Don't open the transparent hole until a frame has been submitted.
            if event == "native-video-first-frame" {
                session.native_frame_presented.store(true, Ordering::Release);
            }
            let _ = app.emit(event, session.id.clone());
        }
    }
}

#[derive(Default)]
struct GpuVideoRecovery {
    header: Option<Vec<u8>>,
    waiting_for_key: bool,
    active_wait: Option<(Instant, Instant)>,
}

impl GpuVideoRecovery {
    fn remember_header(&mut self, header: &[u8]) {
        self.header = Some(header.to_vec());
    }

    fn header(&self) -> Option<&[u8]> {
        self.header.as_deref()
    }

    fn wait_for_key(&mut self) {
        self.waiting_for_key = true;
        self.active_wait = None;
    }

    fn accepts_packet(&mut self, key: bool, queued_at: Instant) -> Result<bool, &'static str> {
        if key {
            self.waiting_for_key = false;
            self.active_wait = None;
        }
        if !self.waiting_for_key {
            return Ok(true);
        }
        // Match queue recovery: only time out while fresh deltas keep arriving.
        let start = self.active_wait
            .filter(|&(_, last)| queued_at.saturating_duration_since(last) < video_packet_queue::MEDIA_IDLE)
            .map_or(queued_at, |(start, _)| start);
        self.active_wait = Some((start, queued_at));
        if queued_at.saturating_duration_since(start) >= video_packet_queue::MAX_ACTIVE_RECOVERY {
            return Err("continuous video input without a CPU fallback keyframe");
        }
        Ok(false)
    }
}

fn lock_presenter_for_ui<'a>(
    slot: &'a PresenterSlot,
    sessions: &NativeSessions,
) -> LockResult<MutexGuard<'a, Option<Box<dyn VideoPresenter>>>> {
    let session = sessions.current();
    let started = Instant::now();
    let guard = slot.lock();
    if let Some(session) = session {
        session.ui_presenter_wait.record(started.elapsed());
    }
    guard
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeStreamView {
    pub serial: String,
    pub scid: String,
    pub port: u16,
    pub width: u32,
    pub height: u32,
    pub web_binary: bool,
    pub(crate) profile: VideoProfile,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeSurfaceView {
    pub hwnd: isize,
    pub parent_hwnd: isize,
    pub width: u32,
    pub height: u32,
}

/// 覆盖层自处理鼠标输入所需的共享句柄。
///
/// 为什么不能靠穿透把鼠标交给下方 canvas：WM_NCHITTEST 返回 HTTRANSPARENT
/// 的穿透只对**同线程**窗口生效，而 WebView2 的内容窗口属于浏览器子进程
/// （msedgewebview2.exe），跨进程穿透不成立——点击会被覆盖层吞掉，表现为
/// "原生模式下完全无法操作手机"。因此覆盖层自己收鼠标事件，直接换算成
/// 视频坐标注入设备触摸；键盘仍留在 WebView2（WS_EX_NOACTIVATE 不抢焦点）。
#[derive(Clone)]
struct SurfaceInput {
    sessions: Arc<NativeSessions>,
    app: AppHandle,
}

static SURFACE_INPUT: Mutex<Option<SurfaceInput>> = Mutex::new(None);

struct SurfaceDrag {
    hwnd: HWND,
    session: Arc<NativeStreamHandle>,
    captured: bool,
}

thread_local! {
    // HWND capture belongs to the popup's UI thread. Don't hold a borrow
    // across Win32 calls: releasing capture may reenter surface_proc.
    static SURFACE_DRAG: std::cell::RefCell<Option<SurfaceDrag>> =
        const { std::cell::RefCell::new(None) };
}

const SURFACE_DRAG_TIMER: usize = 1;
const SURFACE_DRAG_POLL_MS: u32 = 40;

/// Android KEYCODE_BACK / KEYCODE_HOME：覆盖层右键=返回、中键=主页（scrcpy 约定）。
const SURFACE_KEYCODE_BACK: i32 = 4;
const SURFACE_KEYCODE_HOME: i32 = 3;
/// 覆盖层鼠标用的固定指针 ID。
const SURFACE_POINTER_ID: i64 = 1;
// Queue coalescing keys are not scrcpy wire IDs. Keep the popup MOVE lane
// separate even if the web view happens to use the same pointer ID.
const SURFACE_MOVE_QUEUE_KEY: i64 = i64::MIN;

unsafe extern "system" fn surface_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_SWAPBUTTON, WM_CANCELMODE, WM_CAPTURECHANGED, WM_DESTROY, WM_TIMER,
    };
    match message {
        WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEMOVE | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
            surface_mouse(hwnd, message, lparam);
            0
        }
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            surface_finish_drag(hwnd, None);
            0
        }
        WM_TIMER if wparam == SURFACE_DRAG_TIMER => {
            // GetAsyncKeyState takes a physical button; WM_LBUTTONDOWN is
            // the logical primary button, which can be swapped.
            let button = if GetSystemMetrics(SM_SWAPBUTTON) == 0 { VK_LBUTTON } else { VK_RBUTTON };
            surface_watch_drag(hwnd, GetAsyncKeyState(button as i32) < 0);
            0
        }
        WM_DESTROY | WM_SHOWWINDOW if message == WM_DESTROY || wparam == 0 => {
            surface_finish_drag(hwnd, None);
            DefWindowProcW(hwnd, message, wparam, lparam)
        }
        // 窗口类没有注册光标，不设的话悬停时光标会残留成上一个窗口的形状。
        WM_SETCURSOR => {
            SetCursor(LoadCursorW(std::ptr::null_mut(), IDC_ARROW));
            1
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

fn surface_mouse(hwnd: HWND, message: u32, lparam: LPARAM) {
    // GET_X_LPARAM/GET_Y_LPARAM: signed client coordinates even outside the popup.
    let x = (lparam & 0xffff) as i16 as i32;
    let y = ((lparam >> 16) & 0xffff) as i16 as i32;
    match message {
        WM_LBUTTONUP => return surface_finish_drag(hwnd, Some((x, y))),
        WM_MOUSEMOVE => {
            let session = SURFACE_DRAG.with(|drag| drag.borrow().as_ref()
                .filter(|drag| drag.hwnd == hwnd).map(|drag| drag.session.clone()));
            if let Some(session) = session {
                surface_send_touch(&session, hwnd, ACTION_MOVE, x, y);
            }
            return;
        }
        _ => {}
    }
    let occurred_at_ms = matches!(message, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN)
        .then(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64
        });
    let Some(input) = SURFACE_INPUT.lock().ok().and_then(|input| input.clone()) else {
        return;
    };
    let Some(session) = input.sessions.current() else {
        return;
    };
    if let Some(occurred_at_ms) = occurred_at_ms.filter(|_| !session.is_cancelled()) {
        let _ = input.app.emit(
            "native-video-focus",
            NativeVideoFocus {
                id: session.id.clone(),
                occurred_at_ms,
            },
        );
    }
    match message {
        WM_LBUTTONDOWN => surface_begin_drag(hwnd, session, (x, y)),
        WM_RBUTTONDOWN => surface_send_key(&session, SURFACE_KEYCODE_BACK),
        WM_MBUTTONDOWN => surface_send_key(&session, SURFACE_KEYCODE_HOME),
        _ => {}
    }
}

fn surface_begin_drag(hwnd: HWND, session: Arc<NativeStreamHandle>, (x, y): (i32, i32)) {
    use windows_sys::Win32::UI::WindowsAndMessaging::SetTimer;
    if session.is_cancelled() || !session.native_frame_presented.load(Ordering::Acquire) {
        return;
    }
    let previous = SURFACE_DRAG.with(|drag| drag.borrow().as_ref().map(|drag| drag.hwnd));
    if let Some(previous) = previous {
        surface_finish_drag(previous, None);
    }
    let captured = unsafe {
        SetCapture(hwnd);
        GetCapture() == hwnd
    };
    // NOACTIVATE stays in effect. If capture is unavailable/limited to this
    // popup, the timer still notices the physical release outside it.
    if unsafe { SetTimer(hwnd, SURFACE_DRAG_TIMER, SURFACE_DRAG_POLL_MS, None) } == 0 {
        surface_release_capture(hwnd);
        return;
    }
    if !surface_send_touch(&session, hwnd, ACTION_DOWN, x, y) {
        surface_stop_drag_timer(hwnd);
        surface_release_capture(hwnd);
        return;
    }
    SURFACE_DRAG.with(|drag| *drag.borrow_mut() = Some(SurfaceDrag { hwnd, session, captured }));
}

fn surface_watch_drag(hwnd: HWND, button_down: bool) {
    let owns_capture = unsafe { GetCapture() == hwnd };
    let ended = SURFACE_DRAG.with(|drag| {
        drag.borrow().as_ref().is_some_and(|drag| {
            drag.hwnd == hwnd && (!button_down || drag.session.is_cancelled()
                || (drag.captured && !owns_capture))
        })
    });
    if ended {
        surface_finish_drag(hwnd, None);
    }
}

fn surface_stop_drag_timer(hwnd: HWND) {
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::KillTimer(hwnd, SURFACE_DRAG_TIMER) };
}

fn surface_release_capture(hwnd: HWND) {
    unsafe {
        if GetCapture() == hwnd {
            ReleaseCapture();
        }
    }
}

fn surface_finish_drag(hwnd: HWND, point: Option<(i32, i32)>) {
    // Take first: a reentrant WM_CAPTURECHANGED or late WM_LBUTTONUP must
    // not enqueue a second UP, and an old popup must not release a new owner.
    let drag = SURFACE_DRAG.with(|drag| drag.borrow_mut().take_if(|drag| drag.hwnd == hwnd));
    let Some(drag) = drag else { return };
    surface_stop_drag_timer(hwnd);
    let released = point.is_some_and(|(x, y)| {
        surface_send_touch(&drag.session, hwnd, ACTION_UP, x, y)
    });
    if !released {
        // No usable position on capture loss/cancel. Use the writer's last
        // delivered point, and never release another source's touch.
        let _ = drag.session.post_control(None, |control| {
            control.release_touches(|source| source == TouchSource::Surface)
        });
    }
    surface_release_capture(hwnd);
}

/// 把覆盖层客户区坐标换算成视频像素坐标并注入触摸。
fn surface_send_touch(session: &NativeStreamHandle, hwnd: HWND, action: u8, x: i32, y: i32) -> bool {
    if !session.native_frame_presented.load(Ordering::Acquire) {
        return false;
    }
    let Some((video_w, video_h)) = session.video_size() else {
        return false;
    };
    let mut rect: RECT = unsafe { std::mem::zeroed() };
    if unsafe { GetClientRect(hwnd, &mut rect) } == 0 {
        return false;
    }
    let popup_w = (rect.right - rect.left).max(1);
    let popup_h = (rect.bottom - rect.top).max(1);
    let vx = x.clamp(0, popup_w - 1) * video_w as i32 / popup_w;
    let vy = y.clamp(0, popup_h - 1) * video_h as i32 / popup_h;
    let position = TouchPosition { x: vx, y: vy, size: (video_w, video_h) };
    let move_pointer = (action == ACTION_MOVE).then_some(SURFACE_MOVE_QUEUE_KEY);
    session.post_control(move_pointer, move |control| {
        control.touch(TouchSource::Surface, action, SURFACE_POINTER_ID, position).map(|_| ())
    }).is_ok()
}

fn surface_send_key(session: &NativeStreamHandle, keycode: i32) {
    let _ = session.post_control(None, move |control| {
        control.ensure_idle()?;
        control.tap_key(keycode, 0)
    });
}

/// 覆盖层创建/复用成功后挂上会话注册表；每次输入重新获取当前会话。
fn arm_surface_input(state: &NativeSurfaceState, app: &AppHandle) {
    if let Ok(mut input) = SURFACE_INPUT.lock() {
        *input = Some(SurfaceInput {
            sessions: state.sessions.clone(),
            app: app.clone(),
        });
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Extended style of the native video surface.
///
/// `WS_EX_TOPMOST` must not be used here: it makes
/// `IDXGIFactory2::CreateSwapChainForHwnd` fail with `DXGI_ERROR_INVALID_CALL`
/// (0x887A0001). `WS_EX_TOOLWINDOW` 隐藏任务栏按钮，`WS_EX_NOACTIVATE`
/// 防止覆盖层抢占焦点（键盘输入留在主窗）。
/// 不加 WS_EX_TRANSPARENT：覆盖层需要自己接收鼠标事件注入设备触摸
/// （跨进程穿透对 WebView2 不成立，见 SurfaceInput 注释）。
/// 不带 WS_EX_TOOLWINDOW：视频是 owned popup，本就不占用任务栏/Alt-Tab；
/// 而 TOOLWINDOW 会让钉钉等第三方截图工具的智能识别跳过它。去掉后投影区
/// 能被截图工具枚举为独立模块，方便只截视频画面。保留 NOACTIVATE（不抢焦点）。
fn video_surface_ex_style() -> u32 {
    WS_EX_NOACTIVATE
}

fn hwnd_from_isize(value: isize) -> HWND {
    value as *mut c_void
}

/// 精简模式几何（物理像素）：标题栏高度、右侧操作栏宽度、底部反馈栏高度。
///
/// 方案二（几何所有权收归 Rust）：精简模式布局是常量——顶栏 + 全高视频区 +
/// 可选操作栏，视频区等比（letterbox）适配。后端在主窗 WM_SIZE/移动时自己
/// 重算视频矩形并同步覆盖层，窗口拖动/缩放不再依赖前端的矩形推送，
/// 错位从"异步纠正"变为"同步发生"。zoom≠1（画面带 transform）时前端会关闭
/// 本布局，退回前端推送矩形。三项尺寸由前端实测（含页面 zoom 与 DPI 换算），
/// 反馈栏被 CSS 隐藏时测得 0，两种布局都兼容。
#[derive(Clone, Copy)]
struct CompactLayout {
    titlebar_h: i32,
    rail_w: i32,
    footer_h: i32,
}

static COMPACT_LAYOUT: Mutex<Option<(CompactLayout, Weak<NativeSessions>)>> = Mutex::new(None);

// A Win32 owned popup is above every WebView element, including HTML dialogs.
// Keep visibility separate from presenter/session lifetime, including repositions
// or reconnects while the dialog is open.
static VIDEO_POPUP_COVERED: AtomicBool = AtomicBool::new(false);

fn popup_visibility_flag() -> u32 {
    if VIDEO_POPUP_COVERED.load(Ordering::Acquire) {
        SWP_HIDEWINDOW
    } else {
        SWP_SHOWWINDOW
    }
}

/// 覆盖层与主窗的跟随关系。`x/y/width/height` 始终存主窗客户区坐标，
/// 显示时经 `ClientToScreen` 换算成屏幕坐标（顶层窗口用屏幕坐标定位）。
/// HWND 存 isize：裸指针非 Sync，无法放进 static Mutex。
#[derive(Clone)]
struct SurfaceTracker {
    parent: isize,
    popup: isize,
    client_x: i32,
    client_y: i32,
    width: u32,
    height: u32,
    /// 与 NativeSurfaceState 共享：WM_SIZE 重算矩形后同步 ResizeBuffers。
    presenter: PresenterSlot,
    /// 与 NativeSurfaceState 共享：精简几何按视频真实宽高比做 letterbox 适配。
    sessions: Arc<NativeSessions>,
}

impl SurfaceTracker {
    fn reposition(&self) -> bool {
        unsafe {
            let mut point = POINT {
                x: self.client_x,
                y: self.client_y,
            };
            ClientToScreen(hwnd_from_isize(self.parent), &mut point);
            SetWindowPos(
                hwnd_from_isize(self.popup),
                std::ptr::null_mut(),
                point.x,
                point.y,
                self.width as i32,
                self.height as i32,
                SWP_NOACTIVATE | SWP_NOZORDER | popup_visibility_flag(),
            ) != 0
        }
    }

    /// 精简模式：按主窗客户区 + 视频宽高比重算矩形（与前端 CSS 等比适配同式：
    /// 宽取 min(舞台宽, 舞台高×ar)，高由宽推出，居中）。返回矩形是否变化。
    fn refit_compact(&mut self, layout: CompactLayout) -> bool {
        let Some((video_w, video_h)) = self.sessions.video_size() else {
            return false;
        };
        if video_w == 0 || video_h == 0 {
            return false;
        }
        let mut rect: RECT = unsafe { std::mem::zeroed() };
        unsafe {
            GetClientRect(hwnd_from_isize(self.parent), &mut rect);
        }
        let stage_w = (rect.right - rect.left) - layout.rail_w;
        let stage_h = (rect.bottom - rect.top) - layout.titlebar_h - layout.footer_h;
        if stage_w <= 0 || stage_h <= 0 {
            return false;
        }
        let aspect = video_w as f64 / video_h as f64;
        let mut width = stage_w
            .min((stage_h as f64 * aspect).round() as i32)
            .max(1);
        let mut height = ((width as f64) / aspect).round().max(1.0) as i32;
        let mut x = (stage_w - width) / 2;
        let mut y = layout.titlebar_h + (stage_h - height) / 2;
        // 整数舞台尺寸与视频宽高比不可能完全整除，等比适配后上下或左右会剩
        // 1-3px 残差，露出黑底看起来就是"黑条"。等比适配只会让其中一轴留余量，
        // 因此两轴各自独立判定：该轴残差在容差内就铺满舞台该轴（拉伸 <1%，
        // 肉眼不可见）；另一轴保留等比居中 letterbox（最大化等比例明显偏离时）。
        const SNAP_TOLERANCE_PX: i32 = 4;
        if stage_w - width <= SNAP_TOLERANCE_PX {
            width = stage_w;
            x = 0;
        }
        if stage_h - height <= SNAP_TOLERANCE_PX {
            height = stage_h;
            y = layout.titlebar_h;
        }
        if x == self.client_x
            && y == self.client_y
            && width as u32 == self.width
            && height as u32 == self.height
        {
            return false;
        }
        self.client_x = x;
        self.client_y = y;
        self.width = width as u32;
        self.height = height as u32;
        true
    }
}

static TRACKER: Mutex<Option<SurfaceTracker>> = Mutex::new(None);

/// Called by the synchronous Tauri command on the window thread.
pub fn set_video_popup_covered(covered: bool) -> Result<(), String> {
    if VIDEO_POPUP_COVERED.swap(covered, Ordering::AcqRel) == covered {
        return Ok(());
    }
    let tracker = TRACKER.lock().ok().and_then(|guard| guard.clone());
    if let Some(tracker) = tracker {
        if covered {
            surface_finish_drag(hwnd_from_isize(tracker.popup), None);
        }
        if !tracker.reposition() {
            let error = unsafe { GetLastError() };
            // Don't carry a failed hide into future repositions or reconnects.
            VIDEO_POPUP_COVERED.store(false, Ordering::Release);
            return Err(format!("changing video popup visibility failed: {error}"));
        }
    }
    Ok(())
}

/// 精简几何开启且当前是 popup 覆盖层时，按主窗尺寸重算并同步位置与缓冲。
/// 矩形未变时不动（去重，避免 WM_SIZE 风暴期多余 ResizeBuffers）。
fn apply_compact_layout() {
    let layout = COMPACT_LAYOUT
        .lock()
        .ok()
        .and_then(|guard| guard.as_ref().map(|(layout, _)| *layout));
    let Some(layout) = layout else {
        return;
    };
    let tracker = TRACKER.lock().ok().and_then(|mut guard| {
        let tracker = guard.as_mut()?;
        tracker.refit_compact(layout).then(|| tracker.clone())
    });
    let Some(tracker) = tracker else { return };
    tracker.reposition();
    if let Ok(mut slot) = lock_presenter_for_ui(&tracker.presenter, &tracker.sessions) {
        if let Some(presenter) = slot.as_mut() {
            if let Err(error) = presenter.resize(tracker.width, tracker.height) {
                diag_log(&format!("compact refit resize failed: {error}"));
            }
        }
    };
}

/// 精简模式拖动窗口边缘时，在 WM_SIZING 内同步改写建议矩形，强制窗口保持视频
/// 宽高比（舞台区宽/高 = 视频宽/高）：拖动任意边/角，窗口整体等比变化，画面
/// 始终填满舞台，任何拖动态都没有 letterbox 黑边。仅 compact 几何开启且视频
/// 尺寸已知（popup 覆盖层存在）时生效；返回 false 表示不干预默认拖拽。
fn enforce_compact_aspect(hwnd: HWND, edge: usize, rect: *mut RECT) -> bool {
    if rect.is_null() {
        return false;
    }
    let Some((layout, sessions)) = COMPACT_LAYOUT.lock().ok().and_then(|guard| guard.clone())
    else {
        return false;
    };
    let Some((video_w, video_h)) = sessions
        .upgrade()
        .and_then(|sessions| sessions.video_size())
    else {
        return false;
    };
    if video_w == 0 || video_h == 0 {
        return false;
    }
    let aspect = video_w as f64 / video_h as f64;
    unsafe {
        let proposal = &mut *rect;
        // 非客户区（边框/标题栏）尺寸：无边框窗口通常≈0，仍实测以防主题/DPI 差异。
        let mut window_rect: RECT = std::mem::zeroed();
        let mut client_rect: RECT = std::mem::zeroed();
        GetWindowRect(hwnd, &mut window_rect);
        GetClientRect(hwnd, &mut client_rect);
        let chrome_w = (window_rect.right - window_rect.left) - (client_rect.right - client_rect.left);
        let chrome_h = (window_rect.bottom - window_rect.top) - (client_rect.bottom - client_rect.top);
        let new_client_w = (proposal.right - proposal.left) - chrome_w;
        let new_client_h = (proposal.bottom - proposal.top) - chrome_h;
        let stage_w = new_client_w - layout.rail_w;
        let stage_h = new_client_h - layout.titlebar_h - layout.footer_h;
        if stage_w <= 0 || stage_h <= 0 {
            return false;
        }
        // 拖左右边：宽度驱动高度；拖上下边：高度驱动宽度；拖角：以宽度驱动，
        // 保持被拖角的对边固定（上边被拖则改顶边，否则改底边）。
        let height_from_width =
            |width: i32| -> i32 { (width as f64 / aspect).round() as i32 + layout.titlebar_h + layout.footer_h + chrome_h };
        let width_from_height =
            |height: i32| -> i32 { (height as f64 * aspect).round() as i32 + layout.rail_w + chrome_w };
        match edge {
            WMSZ_LEFT | WMSZ_RIGHT | WMSZ_BOTTOMLEFT | WMSZ_BOTTOMRIGHT => {
                let target = height_from_width(stage_w).max(1);
                proposal.bottom = proposal.top + target;
            }
            WMSZ_TOP | WMSZ_BOTTOM => {
                let target = width_from_height(stage_h).max(1);
                proposal.right = proposal.left + target;
            }
            WMSZ_TOPLEFT | WMSZ_TOPRIGHT => {
                let target = height_from_width(stage_w).max(1);
                proposal.top = proposal.bottom - target;
            }
            _ => return false,
        }
    }
    true
}

/// 主窗子类过程：主窗移动/缩放/显示状态变化时，把覆盖层同步到新位置。
/// owned 顶层窗口不会随 owner 移动，必须手动跟随。
unsafe extern "system" fn parent_subclass_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _subclass_id: usize,
    _ref_data: usize,
) -> LRESULT {
    // 精简模式：拖动窗口边缘时强制等比（窗口即画面，无黑边）。
    if message == WM_SIZING && enforce_compact_aspect(hwnd, wparam, lparam as *mut RECT) {
        return 1; // TRUE：已改写建议矩形
    }
    // 精简模式：主窗尺寸变化时先按常量布局 + 视频宽高比同步重算视频矩形
    // （含 ResizeBuffers），再跟随定位——窗口拖动/缩放全程由本消息驱动，
    // 不依赖前端推送，无错位窗口期。apply_compact_layout 内部自锁 TRACKER。
    if message == WM_SIZE {
        apply_compact_layout();
    }
    if matches!(message, WM_MOVE | WM_SIZE | WM_WINDOWPOSCHANGED | WM_SHOWWINDOW) {
        if let Ok(guard) = TRACKER.lock() {
            if let Some(tracker) = guard.as_ref() {
                if tracker.parent == hwnd as isize {
                    tracker.reposition();
                }
            }
        }
    }
    DefSubclassProc(hwnd, message, wparam, lparam)
}

fn install_parent_tracker(
    parent: HWND,
    popup: HWND,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    presenter: PresenterSlot,
    sessions: Arc<NativeSessions>,
) {
    if let Ok(mut guard) = TRACKER.lock() {
        *guard = Some(SurfaceTracker {
            parent: parent as isize,
            popup: popup as isize,
            client_x: x,
            client_y: y,
            width,
            height,
            presenter,
            sessions,
        });
    }
    unsafe {
        SetWindowSubclass(
            parent,
            Some(parent_subclass_proc),
            SURFACE_SUBCLASS_ID,
            0,
        );
    }
}

fn update_tracker_rect(x: i32, y: i32, width: u32, height: u32) {
    if let Ok(mut guard) = TRACKER.lock() {
        if let Some(tracker) = guard.as_mut() {
            tracker.client_x = x;
            tracker.client_y = y;
            tracker.width = width;
            tracker.height = height;
        }
    }
}

fn uninstall_parent_tracker() {
    let parent = TRACKER
        .lock()
        .ok()
        .and_then(|mut guard| guard.take().map(|tracker| tracker.parent));
    if let Some(parent) = parent {
        unsafe {
            RemoveWindowSubclass(
                hwnd_from_isize(parent),
                Some(parent_subclass_proc),
                SURFACE_SUBCLASS_ID,
            );
        }
    }
}

fn set_fallback_reason(state: &NativeSurfaceState, reason: Option<&str>) {
    diag_log(&format!("SURFACE fallback_reason={reason:?}"));
    if let Ok(mut guard) = state.fallback_reason.lock() {
        *guard = reason.map(|value| value.to_string());
    }
}

/// Windows 下隐藏 adb 子进程的控制台窗口（CREATE_NO_WINDOW）：启动链路上每次 adb
/// 调用都会闪出一个黑色终端并拖慢 UI；常驻的 scrcpy server 终端一旦被误关或被
/// QuickEdit 点选冻结，会直接掐断投屏流与控制通道。
fn adb_process() -> ProcessCommand {
    let mut command = ProcessCommand::new("adb");
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    command
}

fn run_adb(args: &[&str]) -> Result<std::process::Output, String> {
    run_adb_with_timeout(args, Duration::from_secs(5))
}

fn run_adb_with_timeout(args: &[&str], timeout: Duration) -> Result<Output, String> {
    run_owned_command(adb_process().args(args), timeout)
        .map_err(|error| format!("failed to run adb: {error}"))
}

fn wait_for_child(child: &mut Child, timeout: Duration) -> io::Result<Option<ExitStatus>> {
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        let remaining = timeout.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            return Ok(None);
        }
        thread::sleep(remaining.min(Duration::from_millis(20)));
    }
}

fn terminate_owned_child(child: &mut Child) -> io::Result<()> {
    // Only terminate our local adb client, never the shared daemon or another run's client.
    let killed = child.kill();
    if wait_for_child(child, Duration::from_secs(1))?.is_some() {
        Ok(())
    } else {
        Err(killed.err().unwrap_or_else(|| {
            io::Error::new(
                io::ErrorKind::TimedOut,
                "child did not exit after termination",
            )
        }))
    }
}

fn command_capture_file() -> io::Result<File> {
    static NEXT_FILE: AtomicU64 = AtomicU64::new(0);
    let id = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
    File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
        .open(std::env::temp_dir().join(format!("slate-adb-{}-{id}.tmp", std::process::id())))
}

fn run_owned_command(command: &mut ProcessCommand, timeout: Duration) -> io::Result<Output> {
    // Files avoid the pipe buffer/EOF dependency: even if an adb subprocess inherits
    // a handle, it cannot block our wait or leave a pipe reader waiting indefinitely.
    let mut stdout = command_capture_file()?;
    let mut stderr = command_capture_file()?;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(stdout.try_clone()?)
        .stderr(stderr.try_clone()?)
        .spawn()?;
    let status = match wait_for_child(&mut child, timeout) {
        Ok(Some(status)) => status,
        pending => {
            if let Err(error) = terminate_owned_child(&mut child) {
                diag_log(&format!("owned adb client termination failed: {error}"));
            }
            return Err(pending.err().unwrap_or_else(|| {
                io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("child timed out after {timeout:?}"),
                )
            }));
        }
    };
    fn read_capture(file: &mut File) -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        file.rewind()?;
        file.take(64 * 1024).read_to_end(&mut bytes)?;
        Ok(bytes)
    }
    Ok(Output {
        status,
        stdout: read_capture(&mut stdout)?,
        stderr: read_capture(&mut stderr)?,
    })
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

fn accept_connection(
    listener: &TcpListener,
    cancel: &AtomicBool,
    timeout: Duration,
    mut while_waiting: impl FnMut() -> Result<(), String>,
) -> Result<Option<TcpStream>, String> {
    let deadline = Instant::now() + timeout;
    loop {
        if cancel.load(Ordering::Acquire) || Instant::now() >= deadline {
            return Ok(None);
        }
        match listener.accept() {
            Ok((stream, _)) => return Ok(Some(stream)),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                while_waiting()?;
                let remaining = deadline.saturating_duration_since(Instant::now());
                thread::sleep(remaining.min(Duration::from_millis(50)));
            }
            Err(error) => return Err(format!("accept failed: {error}")),
        }
    }
}

// A slow codec can send device metadata immediately but take longer than a
// single read poll to configure and send the first video session packet.
fn read_startup_header(
    stream: &mut TcpStream,
    header: &mut [u8],
    cancel: &AtomicBool,
    timeout: Duration,
    mut server_alive: impl FnMut() -> bool,
) -> io::Result<bool> {
    let deadline = Instant::now() + timeout;
    let mut filled = 0;
    while filled < header.len() {
        if cancel.load(Ordering::Acquire) {
            return Ok(false);
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "等待 scrcpy 视频首包超时",
            ));
        }
        stream.set_read_timeout(Some(remaining.min(VIDEO_READ_POLL)))?;
        match stream.read(&mut header[filled..]) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "scrcpy 视频首包不完整",
                ));
            }
            Ok(n) => filled += n,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error)
                if matches!(error.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock) =>
            {
                if cancel.load(Ordering::Acquire) {
                    return Ok(false);
                }
                if !server_alive() {
                    return Err(io::Error::new(
                        io::ErrorKind::BrokenPipe,
                        "scrcpy 在发送视频首包前退出",
                    ));
                }
            }
            Err(error) => return Err(error),
        }
    }
    Ok(true)
}

/// 诊断日志。release 构建没有控制台，eprintln 全部不可见，导致"控制通道为何
/// 断开"只能靠猜。所有关键事件落盘到 %TEMP%\slate-mirror-diag.log。
fn diag_log(message: &str) {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let line = format!("[{secs}] {message}\n");
    let path = std::env::temp_dir().join("slate-mirror-diag.log");
    // 长会话防止日志无限增长（现在每次 STATS 2 秒一条）：超过 2MB 截断重来。
    if let Ok(metadata) = std::fs::metadata(&path) {
        if metadata.len() > 2 * 1024 * 1024 {
            let _ = std::fs::write(&path, "");
        }
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = file.write_all(line.as_bytes());
    }
    eprintln!("{}", line.trim_end());
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TouchSource {
    Web,
    Surface,
    Mcp,
}

#[derive(Clone, Copy)]
struct TouchPosition {
    x: i32,
    y: i32,
    size: (u32, u32),
}

impl TouchPosition {
    fn message(self, source: TouchSource, action: u8, pointer_id: i64) -> [u8; 32] {
        let mouse = source == TouchSource::Surface;
        let active = action != ACTION_UP;
        inject_touch(
            action, pointer_id, self.x, self.y, self.size.0 as u16, self.size.1 as u16,
            if active { 0xffff } else { 0 },
            if mouse && action == ACTION_DOWN { BUTTON_PRIMARY } else { 0 },
            if mouse && active { BUTTON_PRIMARY } else { 0 },
        )
    }
}

#[derive(Default)]
struct SessionControl {
    stream: Option<TcpStream>,
    active_touches: std::collections::HashMap<i64, (TouchSource, TouchPosition)>,
    active_keys: HashSet<i32>,
    mcp_gesture: bool,
}

impl SessionControl {
    fn send(&mut self, bytes: &[u8]) -> Result<(), String> {
        let stream = self
            .stream
            .as_mut()
            .ok_or_else(|| "scrcpy control socket is not connected".to_string())?;
        let result = stream.write_all(bytes);
        // Synchronous diagnostic I/O on every pointer move is opt-in.
        if std::env::var_os("SLATE_DIAG_CTRL").is_some() {
            diag_log(&format!(
                "CTRL TX type={} len={} {result:?}",
                bytes.first().copied().unwrap_or(0xff),
                bytes.len()
            ));
        }
        if let Err(error) = result {
            self.stream = None;
            return Err(format!("write control message failed: {error}"));
        }
        Ok(())
    }

    fn ensure_idle(&self) -> Result<(), String> {
        if self.mcp_gesture || !self.active_touches.is_empty() {
            return Err("native input is busy with an active touch gesture".into());
        }
        Ok(())
    }

    fn begin_mcp_gesture(&mut self) -> Result<(), String> {
        self.ensure_idle()?;
        self.mcp_gesture = true;
        Ok(())
    }

    fn finish_mcp_gesture(&mut self) -> Result<(), String> {
        self.mcp_gesture = false;
        self.release_touches(|source| source == TouchSource::Mcp)
    }

    fn touch(
        &mut self,
        source: TouchSource,
        action: u8,
        pointer_id: i64,
        mut position: TouchPosition,
    ) -> Result<bool, String> {
        let mcp = source == TouchSource::Mcp;
        if self.mcp_gesture != mcp {
            return Ok(false);
        }
        let existing = self.active_touches.get(&pointer_id).copied();
        let owned = existing.filter(|(owner, _)| *owner == source);
        if action == ACTION_DOWN {
            // The GUI has one active pointer. Recover a lost UP on a new
            // DOWN for the *same* local pointer, never a different owner.
            if let Some((owner, previous)) = owned {
                if mcp {
                    return Ok(false);
                }
                self.send(&previous.message(owner, ACTION_UP, pointer_id))?;
                self.active_touches.remove(&pointer_id);
            } else if !mcp && !self.active_touches.is_empty() {
                return Ok(false);
            }
        } else if owned.is_none() {
            return Ok(false);
        }
        // A resize/replacement closes this writer. If geometry is missing
        // or different on a release, use the last successfully sent point.
        if action == ACTION_UP {
            if let Some((_, previous)) = owned.filter(|(_, previous)| previous.size != position.size) {
                position = previous;
            }
        }
        self.send(&position.message(source, action, pointer_id))?;
        if action == ACTION_UP {
            self.active_touches.remove(&pointer_id);
        } else {
            self.active_touches.insert(pointer_id, (source, position));
        }
        Ok(true)
    }

    fn send_idle(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.ensure_idle()?;
        self.send(bytes)
    }

    fn key(&mut self, action: u8, keycode: i32, meta_state: i32) -> Result<(), String> {
        self.send(&inject_keycode(action, keycode, 0, meta_state))?;
        if action == ACTION_DOWN {
            self.active_keys.insert(keycode);
        } else {
            self.active_keys.remove(&keycode);
        }
        Ok(())
    }

    fn tap_key(&mut self, keycode: i32, meta_state: i32) -> Result<(), String> {
        self.key(ACTION_DOWN, keycode, meta_state)?;
        // key() removes it from active_keys only after a successful UP.
        self.key(ACTION_UP, keycode, meta_state)
    }

    fn release_touches(&mut self, matches: impl Fn(TouchSource) -> bool) -> Result<(), String> {
        let touches: Vec<_> = self.active_touches.iter()
            .filter(|(_, (source, _))| matches(*source))
            .map(|(&id, &(source, position))| (id, source, position))
            .collect();
        for (id, source, position) in touches {
            self.send(&position.message(source, ACTION_UP, id))?;
            self.active_touches.remove(&id);
        }
        Ok(())
    }

    fn release_inputs(&mut self, local_only: bool) -> Result<(), String> {
        self.release_touches(|source| !local_only || source != TouchSource::Mcp)?;
        for keycode in self.active_keys.clone() {
            self.key(ACTION_UP, keycode, 0)?;
        }
        Ok(())
    }
}

#[derive(Default)]
struct JoinOnDrop(Option<JoinHandle<()>>);

impl Drop for JoinOnDrop {
    fn drop(&mut self) {
        if let Some(thread) = self.0.take() {
            let _ = thread.join();
        }
    }
}

/// Declared before the pipeline workers so teardown reaches device state only after they exit.
struct StreamDevice<'a> {
    serial: &'a str,
    reverse_name: String,
    server: Option<Child>,
    stay_on_before: Option<String>,
}

impl Drop for StreamDevice<'_> {
    fn drop(&mut self) {
        if let Some(server) = self.server.as_mut() {
            diag_log(&format!(
                "CLEANUP enter server_status={:?}",
                server.try_wait()
            ));
            if let Err(error) = terminate_owned_child(server) {
                diag_log(&format!("scrcpy adb client termination failed: {error}"));
            }
        }
        if let Some(value) = self.stay_on_before.as_deref() {
            let restore = if value == "null" {
                "settings delete global stay_on_while_plugged_in".to_string()
            } else {
                format!("settings put global stay_on_while_plugged_in {value}")
            };
            if let Err(error) = run_adb(&["-s", self.serial, "shell", &restore])
                .and_then(|output| require_adb_success("restore device power setting", &output))
            {
                diag_log(&error);
            }
        }
        let _ = run_adb(&["-s", self.serial, "reverse", "--remove", &self.reverse_name]);
    }
}

struct StreamControlReader<'a> {
    session: &'a NativeStreamHandle,
    shutdown: TcpStream,
    stopping: Arc<AtomicBool>,
    writer: JoinOnDrop,
    _reader: JoinOnDrop,
}

impl Drop for StreamControlReader<'_> {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Release);
        self.session.control.close();
        drop(std::mem::take(&mut self.writer));
        if let Ok(mut size) = self.session.video_size.lock() {
            *size = None;
        }
        // The reader owns a clone, so dropping the writer alone does not unblock it.
        let _ = self.shutdown.shutdown(Shutdown::Both);
    }
}

fn emit_native_error(app: &AppHandle, session: &NativeStreamHandle, message: &str) {
    if !session.is_cancelled() {
        let _ = app.emit(
            "native-video-error",
            NativeVideoError {
                id: session.id.clone(),
                message,
            },
        );
    }
}

fn take_emit_avg(cost: &Mutex<(f64, u64)>) -> f64 {
    match cost.lock().map(|mut cost| std::mem::take(&mut *cost)) {
        Ok((total, count)) if count > 0 => total / count as f64,
        _ => 0.0,
    }
}

fn encoder_boundary_error(
    header: &[u8; PACKET_HEADER_SIZE],
    expected: (u32, u32),
) -> String {
    match VideoSessionPacket::parse(header) {
        Some(meta) if (meta.width, meta.height) != expected =>
            "设备投屏尺寸已改变 · 正在重新同步画面与操作坐标".into(),
        Some(_) => "设备已重新配置视频编码 · 正在同步新画面与操作坐标".into(),
        None => "invalid scrcpy video geometry header".into(),
    }
}

fn run_native_stream(
    app: AppHandle,
    server_path: String,
    port: u16,
    renderer_mode: RendererMode,
    presenter: PresenterSlot,
    listener: TcpListener,
    session: &Arc<NativeStreamHandle>,
    packets: (video_packet_queue::Sender, Arc<video_packet_queue::Receiver>),
) -> Result<(), String> {
    let serial = session.serial.as_str();
    let scid = &session.id.scid;
    let cancel = &session.cancel;
    diag_log(&format!(
        "=== NEW STREAM scid={scid} port={port} serial={serial} ==="
    ));
    let socket_name = format!("scrcpy_{scid}");
    // jar 路径固定（不带 scid），配合存在性检查实现跨会话缓存，避免每次启动重复 push。
    let remote_jar = "/data/local/tmp/scrcpy-server-v5.0.1.jar".to_string();
    // clipboard_autosync=true：让 server 回报设备剪贴板变化并对 SET_CLIPBOARD
    // 回 ACK_CLIPBOARD（中文输入依赖此路径）。
    // cleanup=false：退出时不改动设备端残留状态，避免影响后续会话。
    let encoder_options = session.video_profile.scrcpy_options();
    let server_options = format!(
        "CLASSPATH={remote_jar} app_process / com.genymobile.scrcpy.Server 5.0.1 scid={scid} log_level=debug video=true {encoder_options} stay_awake=true audio=false control=true cleanup=false clipboard_autosync=true send_device_meta=true send_frame_meta=true send_stream_meta=true"
    );
    diag_log(&format!("SERVER CMD {server_options}"));

    let _ = run_adb(&[
        "-s",
        serial,
        "reverse",
        "--remove",
        &format!("localabstract:{socket_name}"),
    ]);
    // 仅当设备上不存在该 jar 时才 push（缓存命中可省去数百 ms 传输）。
    let exists = run_adb(&["-s", serial, "shell", "[", "-f", &remote_jar, "]", "&&", "echo", "ok"]);
    let need_push = match &exists {
        Ok(output) => !String::from_utf8_lossy(&output.stdout).contains("ok"),
        Err(_) => true,
    };
    if session.is_cancelled() {
        return Ok(());
    }
    if need_push {
        let push = run_adb_with_timeout(
            &["-s", serial, "push", &server_path, &remote_jar],
            Duration::from_secs(30),
        )?;
        require_adb_success("adb push", &push)?;
    }
    if session.is_cancelled() {
        return Ok(());
    }
    let mut device = StreamDevice {
        serial,
        reverse_name: format!("localabstract:{socket_name}"),
        server: None,
        stay_on_before: None,
    };
    let reverse = run_adb(&[
        "-s",
        serial,
        "reverse",
        &device.reverse_name,
        &format!("tcp:{port}"),
    ])?;
    require_adb_success("adb reverse", &reverse)?;

    // 只清理"我们自己 scid"的残留 server，绝不能全局 pkill：
    // 全局 pkill 会杀掉 Cove/QtScrcpy 等其它投屏工具的 server，触发它们
    // 自动重启并反过来抢占同一个显示编码器，把我们的 server 挤掉 ——
    // 表现就是"不操作也在几秒内断开，server 日志只有 Terminated 无错误"。
    let _ = run_adb(&[
        "-s",
        serial,
        "shell",
        &format!("pkill -f 'scid={scid}'; true"),
    ]);
    thread::sleep(Duration::from_millis(200));
    if session.is_cancelled() {
        return Ok(());
    }

    // Snapshot before either scrcpy or svc changes the setting. The next run
    // cannot observe it until StreamDevice has restored it.
    let stay_on_before = run_adb(&[
        "-s",
        serial,
        "shell",
        "settings get global stay_on_while_plugged_in",
    ])
    .ok()
    .filter(|output| output.status.success())
    .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
    .filter(|value| {
        value == "null" || (!value.is_empty() && value.bytes().all(|c| c.is_ascii_digit()))
    });
    if session.is_cancelled() {
        return Ok(());
    }

    // server 的 stdout/stderr 落盘：release 构建没有控制台，之前丢到 null 导致
    // "控制通道为何被 server 关闭"完全不可见。日志在 %TEMP%\slate-scrcpy-server.log。
    let server_log = std::env::temp_dir().join("slate-scrcpy-server.log");
    let (log_out, log_err) = match std::fs::File::create(&server_log) {
        Ok(file) => match file.try_clone() {
            Ok(clone) => (Stdio::from(file), Stdio::from(clone)),
            Err(_) => (Stdio::from(file), Stdio::null()),
        },
        Err(_) => (Stdio::null(), Stdio::null()),
    };
    let server = adb_process()
        .args(["-s", serial, "shell", &server_options])
        .stdin(Stdio::null())
        .stdout(log_out)
        .stderr(log_err)
        .spawn()
        .map_err(|error| format!("failed to start scrcpy server: {error}"))?;
    diag_log(&format!("SERVER spawned pid={}", server.id()));
    device.stay_on_before = stay_on_before;
    let server = device.server.insert(server);
    let _ = run_adb(&["-s", serial, "shell", "svc power stayon true"]);

    let connection = accept_connection(&listener, cancel, SCRCPY_CONNECT_TIMEOUT, || {
        if matches!(server.try_wait(), Ok(Some(_)) | Err(_)) {
            return Err("scrcpy server exited before connecting video".into());
        }
        Ok(())
    })?;

    let Some(mut stream) = connection else {
        return if session.is_cancelled() {
            Ok(())
        } else {
            Err("scrcpy video socket did not connect within 8 seconds".into())
        };
    };
    stream.set_nonblocking(false)
        .map_err(|error| format!("set blocking video socket failed: {error}"))?;
    const DEVICE_META_SIZE: usize = 64;
    const SESSION_OFFSET: usize = DEVICE_META_SIZE + 4;
    let mut header = [0u8; SESSION_OFFSET + PACKET_HEADER_SIZE];
    let startup = Instant::now();
    if !read_startup_header(&mut stream, &mut header, cancel, SCRCPY_CONNECT_TIMEOUT, || {
        matches!(server.try_wait(), Ok(None))
    })
    .map_err(|error| format!("read video startup header failed: {error}"))?
    {
        return Ok(());
    }
    let codec_id = header[DEVICE_META_SIZE..SESSION_OFFSET].try_into().unwrap();
    if VideoCodec::from_id(u32::from_be_bytes(codec_id)) != VideoCodec::H264 {
        return Err("native stream is not H.264".to_string());
    }
    let session_meta = header[SESSION_OFFSET..].try_into().unwrap();
    let meta = VideoSessionPacket::parse(session_meta)
        .ok_or("first packet is not a session packet")?;
    diag_log(&format!(
        "VIDEO startup header in {:.0}ms",
        startup.elapsed().as_secs_f64() * 1000.0
    ));

    // scrcpy only pushes frames when the device screen changes; a static
    // screen produces no packets for arbitrarily long periods. A long read
    // timeout would tear down a healthy stream, so poll with a short timeout
    // and treat idleness as "no new frame yet".
    stream
        .set_read_timeout(Some(VIDEO_READ_POLL))
        .map_err(|error| format!("set_read_timeout failed: {error}"))?;

    let (width, height) = (meta.width, meta.height);
    if width == 0 || height == 0 || width > u32::from(u16::MAX) || height > u32::from(u16::MAX) {
        return Err("invalid scrcpy video dimensions".into());
    }
    let Some(control_stream) =
        accept_connection(&listener, cancel, SCRCPY_CONNECT_TIMEOUT, || Ok(()))?
    else {
        return if session.is_cancelled() {
            Ok(())
        } else {
            Err("scrcpy control socket did not connect".into())
        };
    };
    // accept() 得到的 socket 在 Windows 下会继承监听套接字的非阻塞状态，
    // 必须显式转回阻塞：否则下面的读取线程会立刻拿到 WouldBlock，
    // 被误判成"控制通道已断开"，表现为一点投屏就自动关闭。
    if let Err(error) = control_stream.set_nonblocking(false) {
        return Err(format!("set control blocking failed: {error}"));
    }
    let _ = control_stream.set_nodelay(true);
    // 持续读取设备->主机消息（剪贴板等）：控制通道真正断开时立即上报，
    // 避免"视频还在但触摸全部失效"的半死状态。
    control_stream
        .set_write_timeout(Some(Duration::from_millis(250)))
        .map_err(|error| format!("set control write timeout failed: {error}"))?;
    let mut reader = control_stream
        .try_clone()
        .map_err(|error| format!("clone control reader failed: {error}"))?;
    let shutdown = control_stream
        .try_clone()
        .map_err(|error| format!("clone control shutdown socket failed: {error}"))?;
    let stopping = Arc::new(AtomicBool::new(false));
    let reader_app = app.clone();
    let reader_session = session.clone();
    let reader_stopping = stopping.clone();
    let reader_thread = thread::spawn(move || {
        diag_log("CTRL reader thread started");
        // device -> host 消息需要按协议分帧：0 = CLIPBOARD(u32 len + utf8)，
        // 1 = ACK_CLIPBOARD(u64 sequence)。不解析就无法区分"无数据"和"边界错位"，
        // 也永远发现不了我们发的消息被 server 拒绝。
        let mut pending: Vec<u8> = Vec::new();
        let mut buf = [0u8; 4096];
        let mut total_rx = 0usize;
        let started = Instant::now();
        loop {
            let read = reader.read(&mut buf);
            if reader_session.is_cancelled() || reader_stopping.load(Ordering::Acquire) {
                break;
            }
            match read {
                Ok(0) => {
                    reader_session.control.close();
                    diag_log(&format!(
                        "CTRL EOF after {}ms total_rx={total_rx}",
                        started.elapsed().as_millis()
                    ));
                    emit_native_error(&reader_app, &reader_session, "控制通道已断开");
                    break;
                }
                Ok(n) => {
                    total_rx += n;
                    diag_log(&format!(
                        "CTRL RX {n} bytes total={total_rx} first_type={}",
                        buf[0]
                    ));
                    pending.extend_from_slice(&buf[..n]);
                    // 丢弃已完成的消息，只保留不完整的尾巴。
                    loop {
                        if pending.is_empty() {
                            break;
                        }
                        match pending[0] {
                            0 => {
                                if pending.len() < 5 {
                                    break;
                                }
                                let len = u32::from_be_bytes([
                                    pending[1], pending[2], pending[3], pending[4],
                                ]) as usize;
                                if len > 100_000 {
                                    pending.clear();
                                    break;
                                }
                                if pending.len() < 5 + len {
                                    break;
                                }
                                // 设备剪贴板内容：解析后发事件给前端写入电脑剪贴板，
                                // 实现 scrcpy 的"手机复制 → 电脑粘贴"自动同步。
                                if let Ok(text) = std::str::from_utf8(&pending[5..5 + len]) {
                                    if !text.is_empty() {
                                        let _ = reader_app.emit(
                                            "device-clipboard-changed",
                                            NativeClipboard {
                                                id: reader_session.id.clone(),
                                                text,
                                            },
                                        );
                                    }
                                }
                                pending.drain(..5 + len);
                            }
                            1 => {
                                if pending.len() < 9 {
                                    break;
                                }
                                pending.drain(..9);
                            }
                            // 未知类型无法推断长度：丢弃缓冲，避免后续全部错位。
                            // 记录原始字节：若为 0xff/0x00 长串，通常是我们发出的消息
                            // 被 server 判为非法后它关闭通道前的残留。
                            _ => {
                                diag_log(&format!(
                                    "CTRL device msg UNKNOWN type={} pending={:02x?}",
                                    pending[0],
                                    &pending[..pending.len().min(32)]
                                ));
                                pending.clear();
                                break;
                            }
                        }
                    }
                }
                // 无数据可读不是断开，继续等待。
                Err(error)
                    if error.kind() == std::io::ErrorKind::WouldBlock
                        || error.kind() == std::io::ErrorKind::TimedOut
                        || error.kind() == std::io::ErrorKind::Interrupted =>
                {
                    continue;
                }
                Err(error) => {
                    reader_session.control.close();
                    diag_log(&format!(
                        "CTRL read ERROR error={error} kind={:?}",
                        error.kind()
                    ));
                    emit_native_error(&reader_app, &reader_session, "控制通道读取失败");
                    break;
                }
            }
        }
    });
    let mut control_connection = StreamControlReader {
        session,
        shutdown,
        stopping,
        writer: JoinOnDrop::default(),
        _reader: JoinOnDrop(Some(reader_thread)),
    };
    if session.is_cancelled() {
        return Ok(());
    }
    *session
        .video_size
        .lock()
        .map_err(|_| "video size state lock failed")? = Some((width, height));
    session.control.open()?;
    let writer_session = session.clone();
    let writer_app = app.clone();
    let writer_stopping = control_connection.stopping.clone();
    control_connection.writer.0 = Some(
        thread::Builder::new()
            .name("mirror-control-writer".into())
            .spawn(move || {
                if let Err(error) = writer_session.run_control_writer(control_stream, (width, height)) {
                    if !writer_stopping.load(Ordering::Acquire) {
                        emit_native_error(&writer_app, &writer_session, &error);
                    }
                }
            })
            .map_err(|error| format!("start mirror control writer: {error}"))?,
    );
    if session.is_cancelled() {
        return Ok(());
    }
    eprintln!("native video stream connected: h264 {width}x{height}");
    let _ = app.emit(
        "native-video-opened",
        NativeVideoSession {
            id: session.id.clone(),
            width,
            height,
            codec: "h264".to_string(),
        },
    );

    let mut packet_count = 0u64;
    let mut config_packets = 0u64;
    let mut key_frames = 0u64;
    let mut bytes = 0u64;
    let emitted = Arc::new(AtomicU64::new(0));
    let emit_cost = Arc::new(Mutex::new((0.0, 0u64)));
    let mut last_stats = Instant::now();
    // 统计样本（仅用于诊断，不影响数据流）：读包间隔，每 2 秒窗口重置。
    let read_intervals = RecentMillis::default();
    let mut last_read_at: Option<Instant> = None;
    let mut window_reads: u64 = 0;
    // 原生渲染管线：解码与呈递移出 socket 读循环。读循环只把包推进有界
    // 队列；默认解码线程保住 H.264 参考链，独立呈递线程只画最新 CPU 帧。
    // 实验 GPU 路径在解码线程内提交 DXGI sample，避免经 COM 跨线程传递。
    // 否则 Present 的 vsync 阻塞 + CPU NV12→BGRA 转换会拖住 socket 读取，
    // 形成 TCP 背压，延迟单调增长（可感的"越用越卡"），每帧纹理分配抖动
    // 还会顶死 server。
    let decoded_frames = Arc::new(AtomicU64::new(0));
    let native_presentation = Arc::new(NativePresentation::default());
    // 最新帧槽：seq 单调递增；呈递线程条件等待新帧，100ms 超时轮询退出信号。
    let latest_frame: Arc<(Mutex<Option<(u64, DecodedFrame)>>, Condvar)> =
        Arc::new((Mutex::new(None), Condvar::new()));
    // 管线级错误槽：解码/呈递线程失败时由读循环下一轮取走并终止流。
    let pipeline_fatal: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    // 管线退出信号：run_native_stream 任意路径返回时由 guard 置位（含早退）。
    // 与用户停止的 cancel 严格分开——cancel=false 时前端才收到断开事件，
    // 若误置 cancel 会让真实断流静默，破坏前端自动恢复。
    let pipeline_stop = Arc::new(AtomicBool::new(false));
    struct PipelineGuard {
        stop: Arc<AtomicBool>,
        latest: Arc<(Mutex<Option<(u64, DecodedFrame)>>, Condvar)>,
        // Close/wake the packet worker before joining it, including on early return.
        packets: Option<video_packet_queue::Sender>,
        presenter: JoinOnDrop,
        consumer: JoinOnDrop,
    }
    impl Drop for PipelineGuard {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            drop(self.packets.take());
            self.latest.1.notify_all();
        }
    }
    let (packet_tx, packet_rx) = packets;
    let mut pipeline = PipelineGuard {
        stop: pipeline_stop.clone(),
        latest: latest_frame.clone(),
        packets: Some(packet_tx),
        presenter: JoinOnDrop::default(),
        consumer: JoinOnDrop::default(),
    };
    // Stop accepting input before Drop can wait for a stalled video worker.
    struct CloseControlFirst<'a>(&'a NativeStreamHandle);
    impl Drop for CloseControlFirst<'_> {
        fn drop(&mut self) {
            self.0.control.close();
        }
    }
    let _close_control_first = CloseControlFirst(session);
    let queue_delays = Arc::new(RecentMillis::default());
    let decode_work = Arc::new(RecentMillis::default());
    let present_work = Arc::new(RecentMillis::default());
    if uses_native_pipeline(renderer_mode) {
        let present_latest = latest_frame.clone();
        let present_presenter = presenter.clone();
        let present_session = session.clone();
        let cpu_presentation = native_presentation.clone();
        let present_cost = present_work.clone();
        let present_stop = pipeline_stop.clone();
        let present_fatal = pipeline_fatal.clone();
        let present_app = app.clone();
        pipeline.presenter.0 = Some(thread::spawn(move || {
            let mut last_seq = 0u64;
            loop {
                let frame = {
                    let (lock, cvar) = &*present_latest;
                    let mut guard = match lock.lock() {
                        Ok(value) => value,
                        Err(_) => break,
                    };
                    loop {
                        if present_session.is_cancelled() || present_stop.load(Ordering::Relaxed) {
                            return;
                        }
                        if guard.as_ref().is_some_and(|(seq, _)| *seq != last_seq) {
                            break;
                        }
                        guard = match cvar.wait_timeout(guard, Duration::from_millis(100)) {
                            Ok((value, _)) => value,
                            Err(_) => return,
                        };
                    }
                    match guard.take() {
                        Some((seq, frame)) => {
                            last_seq = seq;
                            frame
                        }
                        None => continue,
                    }
                };
                // 只呈递最新帧：过期帧永不进 GPU，延迟以呈递周期为上界。
                // NV12 直呈：色彩转换在像素着色器完成，省掉 CPU to_bgra。
                let started = Instant::now();
                let result = match present_presenter.lock() {
                    Ok(mut guard) => {
                        // Cancellation may have raced with acquiring the shared surface lock.
                        if present_session.is_cancelled() || present_stop.load(Ordering::Relaxed) {
                            return;
                        }
                        match guard.as_mut() {
                            Some(active) => active.present_nv12(frame.as_frame()),
                            None => continue,
                        }
                    }
                    Err(_) => Err("presenter lock failed".to_string()),
                };
                present_cost.record(started.elapsed());
                match result {
                    Ok(()) => cpu_presentation.record(&present_app, &present_session, NATIVE_CPU_NV12),
                    Err(error) => {
                        present_session.control.close();
                        diag_log(&format!("PRESENT failed: {error}"));
                        if let Ok(mut fatal) = present_fatal.lock() {
                            *fatal = Some(format!("native present failed: {error}"));
                        }
                        return;
                    }
                }
            }
        }));
        let decode_latest = latest_frame.clone();
        let decode_stop = pipeline_stop.clone();
        let decode_fatal = pipeline_fatal.clone();
        let decode_decoded = decoded_frames.clone();
        let delays = queue_delays.clone();
        let decode_cost = decode_work.clone();
        let decode_session = session.clone();
        let gpu_presenter = presenter.clone();
        let gpu_presentation = native_presentation.clone();
        let gpu_present_cost = present_work.clone();
        let gpu_app = app.clone();
        pipeline.consumer.0 = Some(thread::spawn(move || {
            // App windows may come and go. Obtain the device actually used by
            // the presenter, not a second adapter from an independent factory.
            let com = if std::env::var("SLATE_NATIVE_GPU_DECODE").as_deref() == Ok("1") {
                match VideoCom::enter() {
                    Ok(guard) => Some(guard),
                    Err(error) => {
                        diag_log(&format!("NATIVE GPU unavailable; using CPU: {error}"));
                        None
                    }
                }
            } else {
                None
            };
            let mut gpu = if com.is_some() {
                let setup = (|| {
                    let slot = gpu_presenter.lock().map_err(|_| "presenter lock failed")?;
                    slot.as_ref().and_then(|active| active.gpu_decode_device())
                        .ok_or("native presenter has no D3D11 device")
                })();
                match setup {
                    Ok(device) => Some(device),
                    Err(error) => {
                        diag_log(&format!("NATIVE GPU unavailable; using CPU: {error}"));
                        None
                    }
                }
            } else {
                None
            };
            // Declared after the COM guard so MF objects are released first on every exit.
            let mut decoder: Option<H264Decoder> = None;
            let mut recovery = GpuVideoRecovery::default();
            let mut seq = 0u64;
            let fail_cpu_pipeline = |error| {
                decode_session.control.close();
                if let Ok(mut fatal) = decode_fatal.lock() {
                    *fatal = Some(error);
                }
            };
            while let Some(message) = packet_rx.recv() {
                if decode_session.is_cancelled() || decode_stop.load(Ordering::Relaxed) {
                    break;
                }
                if message.config {
                    if let Some(device) = gpu.as_ref() {
                        recovery.remember_header(&message.data);
                        let result = match decoder.as_mut() {
                            Some(active) => active.restart_from_header(&message.data),
                            None => H264Decoder::new_gpu(width, height, &message.data, device)
                                .map(|value| decoder = Some(value)),
                        };
                        match result {
                            Ok(()) => continue,
                            Err(error) => {
                                if let Err(removed) = unsafe { device.GetDeviceRemovedReason() } {
                                    fail_cpu_pipeline(format!("native D3D11 device lost: {removed}"));
                                    return;
                                }
                                diag_log(&format!("NATIVE GPU decoder setup failed; using CPU: {error}"));
                                decoder = None;
                                gpu = None;
                                recovery.wait_for_key();
                            }
                        }
                    } else if recovery.header().is_some() {
                        recovery.remember_header(&message.data);
                    }
                    // Initial/config change/overload all start a clean reference chain.
                    let result = if let Some(active) = decoder.as_mut() {
                        active.restart_from_header(&message.data)
                    } else {
                        H264Decoder::new(width, height, &message.data)
                            .map(|value| decoder = Some(value))
                    };
                    if let Err(error) = result {
                        fail_cpu_pipeline(format!("native decoder setup failed: {error}"));
                        return;
                    }
                    continue;
                }
                if let Some(device) = gpu.as_ref() {
                    let Some(active) = decoder.as_mut() else { continue };
                    delays.record(message.queued_at.elapsed());
                    let started = Instant::now();
                    let decoded = active.decode_surface(&message.data);
                    decode_cost.record(started.elapsed());
                    let result = match decoded {
                        Ok(Some(frame)) => {
                            decode_decoded.fetch_add(1, Ordering::Relaxed);
                            let started = Instant::now();
                            let present = match gpu_presenter.lock() {
                                Ok(mut slot) => {
                                    if decode_session.is_cancelled() || decode_stop.load(Ordering::Relaxed) {
                                        return;
                                    }
                                    if let Some(active) = slot.as_mut() {
                                        active.present_gpu_nv12(&frame)
                                    } else {
                                        continue;
                                    }
                                }
                                Err(_) => Err("presenter lock failed".into()),
                            };
                            gpu_present_cost.record(started.elapsed());
                            present.map(|submitted| {
                                if submitted {
                                    gpu_presentation.record(&gpu_app, &decode_session, NATIVE_GPU_D3D11);
                                }
                            })
                        }
                        Ok(None) => Ok(()),
                        Err(error) => Err(error),
                    };
                    match result {
                        Ok(()) => continue,
                        Err(error) => {
                            if let Err(removed) = unsafe { device.GetDeviceRemovedReason() } {
                                fail_cpu_pipeline(format!("native D3D11 device lost: {removed}"));
                                return;
                            }
                            diag_log(&format!("NATIVE GPU video failed; waiting for a keyframe to use CPU: {error}"));
                            decoder = None;
                            gpu = None;
                            recovery.wait_for_key();
                        }
                    }
                }
                match recovery.accepts_packet(message.key, message.queued_at) {
                    Ok(true) => {}
                    Ok(false) => continue,
                    Err(error) => {
                        fail_cpu_pipeline(error.to_string());
                        return;
                    }
                }
                if decoder.is_none() {
                    let Some(header) = recovery.header() else { continue };
                    match H264Decoder::new(width, height, header) {
                        Ok(active) => decoder = Some(active),
                        Err(error) => {
                            fail_cpu_pipeline(format!("native CPU fallback setup failed: {error}"));
                            return;
                        }
                    }
                }
                let Some(active) = decoder.as_mut() else {
                    continue;
                };
                delays.record(message.queued_at.elapsed());
                let started = Instant::now();
                let decoded = active.decode(&message.data);
                decode_cost.record(started.elapsed());
                match decoded {
                    Ok(Some(frame)) => {
                        decode_decoded.fetch_add(1, Ordering::Relaxed);
                        seq += 1;
                        let (lock, cvar) = &*decode_latest;
                        if let Ok(mut guard) = lock.lock() {
                            *guard = Some((seq, frame));
                        }
                        cvar.notify_one();
                    }
                    Ok(None) => {}
                    Err(error) => {
                        fail_cpu_pipeline(format!("native decode failed: {error}"));
                        return;
                    }
                }
            }
        }));
    } else if session.web_reader.get().is_none() {
        let worker_app = app.clone();
        let worker_session = session.clone();
        let worker_stop = pipeline_stop.clone();
        let worker_fatal = pipeline_fatal.clone();
        let worker_emitted = emitted.clone();
        let worker_emit_cost = emit_cost.clone();
        let delays = queue_delays.clone();
        pipeline.consumer.0 = Some(thread::spawn(move || {
            while let Some(message) = packet_rx.recv() {
                if worker_session.is_cancelled() || worker_stop.load(Ordering::Relaxed) {
                    break;
                }
                if !message.config {
                    delays.record(message.queued_at.elapsed());
                }
                let started = Instant::now();
                if worker_app.emit(
                    "native-scrcpy-packet",
                    NativeH264Packet {
                        id: worker_session.id.clone(),
                        config: message.config,
                        key: message.key,
                        pts: message.pts,
                        data: BASE64.encode(&message.data),
                    },
                ).is_err() {
                    if let Ok(mut fatal) = worker_fatal.lock() {
                        *fatal = Some("Web 视频包投递失败".into());
                    }
                    break; // Never deliver a partial chain.
                }
                let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
                if let Ok(mut cost) = worker_emit_cost.lock() {
                    cost.0 += elapsed_ms;
                    cost.1 += 1;
                }
                worker_emitted.fetch_add(1, Ordering::Relaxed);
            }
        }));
    }
    let packet_tx = pipeline.packets.as_ref().expect("video packet sender");
    let mut dumped_deltas = 0u64;
    let dump_dir = std::path::PathBuf::from("evidence/local/h264-dump");
    if std::env::var_os("SLATE_DUMP_H264").is_some() {
        let _ = std::fs::create_dir_all(&dump_dir);
    }
    let emit_stats = |app: &AppHandle,
                      width: u32,
                      height: u32,
                      packets: u64,
                      config_packets: u64,
                      key_frames: u64,
                      bytes: u64,
                      read_p95_ms: f64,
                      emit_avg_ms: f64,
                      read_per_sec: f64| {
        let render_frame_interval_p95_ms = native_presentation.intervals.take_p95();
        let host_queue_resyncs = packet_tx.resyncs();
        let host_video_queue_p95_ms = if session.web_reader.get().is_some() {
            session.web_queue_delay.take_p95()
        } else {
            queue_delays.take_p95()
        };
        let decoder_queue_delay_p95_ms = if uses_native_pipeline(renderer_mode) {
            host_video_queue_p95_ms
        } else {
            0.0
        };
        let ui_presenter_lock_wait_p95_ms = session.ui_presenter_wait.take_p95();
        if session.is_cancelled() {
            return;
        }
        let native_decode_work_p95_ms = decode_work.take_p95();
        let native_present_work_p95_ms = present_work.take_p95();
        let decoder_path = native_presentation.decoder_path();
        let (mut queue_samples, mut job_samples) = session.control.take_timing();
        let control_queue_p95_ms = p95_of(&mut queue_samples);
        let control_job_p95_ms = p95_of(&mut job_samples);
        let _ = app.emit(
            "native-video-stats",
            NativeVideoStats {
                id: session.id.clone(),
                width,
                height,
                packets,
                config_packets,
                key_frames,
                bytes,
                emitted: emitted.load(Ordering::Relaxed) + session.web_delivered.load(Ordering::Relaxed),
                queue_full: host_queue_resyncs,
                read_p95_ms,
                emit_avg_ms,
                render_frame_interval_p95_ms,
                decoder_queue_delay_p95_ms,
                ui_presenter_lock_wait_p95_ms,
                host_queue_resyncs,
                host_video_queue_p95_ms,
                native_decode_work_p95_ms,
                native_present_work_p95_ms,
                decoder_path,
                control_queue_p95_ms,
                control_job_p95_ms,
                read_per_sec,
            },
        );
        diag_log(&format!(
            "STATS packets={packets} decoded={} presented={} decoder_path={path} host_resync={host_queue_resyncs} read_p95={read_p95_ms:.1}ms emit_avg={emit_avg_ms:.1}ms host_queue_p95={host_video_queue_p95_ms:.1}ms decode_p95={native_decode_work_p95_ms:.1}ms present_p95={native_present_work_p95_ms:.1}ms render_interval_p95={render_frame_interval_p95_ms:.1}ms ui_lock_p95={ui_presenter_lock_wait_p95_ms:.1}ms control_queue_p95={control_queue_p95_ms:.1}ms control_job_p95={control_job_p95_ms:.1}ms reads/s={read_per_sec:.1}",
            decoded_frames.load(Ordering::Relaxed),
            native_presentation.frames.load(Ordering::Relaxed),
            path = decoder_path.unwrap_or("-"),
        ));
    };

    let take_fatal = || {
        pipeline_fatal
            .lock()
            .ok()
            .and_then(|mut guard| guard.take())
    };
    loop {
        if session.is_cancelled() {
            break;
        }
        // 解码/呈递线程的失败转为流错误，走统一清理与前端断开事件。
        if let Some(fatal) = take_fatal() {
            return Err(fatal);
        }
        let mut header = [0u8; PACKET_HEADER_SIZE];
        let mut header_filled = 0usize;
        while header_filled < header.len() {
            match stream.read(&mut header[header_filled..]) {
                Ok(0) => {
                    session.control.close();
                    diag_log(&format!(
                        "VIDEO EOF reading header filled={header_filled}/{}",
                        header.len()
                    ));
                    break;
                }
                Ok(n) => header_filled += n,
                Err(error)
                    if error.kind() == std::io::ErrorKind::TimedOut
                        || error.kind() == std::io::ErrorKind::WouldBlock =>
                {
                    if session.is_cancelled() {
                        break;
                    }
                    if let Some(fatal) = take_fatal() {
                        return Err(fatal);
                    }
                    // server 进程已退出但 adb 隧道保持半开（无 FIN）时，read 会永远
                    // 超时空转：前端卡在最后一帧且控制全部失败。探测进程存活，退出即报错走恢复流。
                    if matches!(server.try_wait(), Ok(Some(_)) | Err(_)) {
                        session.control.close();
                        diag_log("VIDEO read timeout: scrcpy server exited -> stream failed");

                        return Err("scrcpy server 进程已退出，视频流中断".to_string());
                    }
                    continue;
                }
                Err(error) => {
                    session.control.close();
                    diag_log(&format!("VIDEO read header ERROR {error}"));

                    return Err(format!("read packet header failed: {error}"));
                }
            }
        }
        if header_filled < header.len() {
            break;
        }
        if header[0] & 0x80 != 0 {
            // The server has begun a new capture session. Even equal sizes
            // can represent 180° rotation. Fail closed until the renderer
            // supports in-place first-frame acknowledgement per encoder epoch.
            session.control.close();
            session.input_epoch.fetch_add(1, Ordering::AcqRel);
            return Err(encoder_boundary_error(&header, (width, height)));
        }
        let Some(packet) = VideoPacketHeader::parse(&header) else {
            return Err("invalid media packet header".to_string());
        };
        let size = packet.size as usize;
        if size == 0 || size > MAX_VIDEO_PAYLOAD {
            return Err("invalid media packet size".to_string());
        }
        let mut payload = vec![0u8; size];
        let mut payload_filled = 0usize;
        while payload_filled < payload.len() {
            match stream.read(&mut payload[payload_filled..]) {
                Ok(0) => {
                    session.control.close();
                    diag_log(&format!(
                        "VIDEO EOF reading payload filled={payload_filled}/{}",
                        payload.len()
                    ));
                    break;
                }
                Ok(n) => payload_filled += n,
                Err(error)
                    if error.kind() == std::io::ErrorKind::TimedOut
                        || error.kind() == std::io::ErrorKind::WouldBlock =>
                {
                    if session.is_cancelled() {
                        break;
                    }
                    if let Some(fatal) = take_fatal() {
                        return Err(fatal);
                    }
                    if matches!(server.try_wait(), Ok(Some(_)) | Err(_)) {
                        session.control.close();
                        diag_log("VIDEO read timeout: scrcpy server exited -> stream failed");

                        return Err("scrcpy server 进程已退出，视频流中断".to_string());
                    }
                    continue;
                }
                Err(error) => {
                    session.control.close();
                    diag_log(&format!("VIDEO read payload ERROR {error}"));

                    return Err(format!("read packet payload failed: {error}"));
                }
            }
        }
        if payload_filled < payload.len() {
            break;
        }

        packet_count += 1;
        let read_now = Instant::now();
        if let Some(prev) = last_read_at {
            let gap = read_now.duration_since(prev);
            // 超过 200ms 视为静止空档（编码器不出帧），不计入 p95，
            // 否则静止画面会把 p95 抬到百毫秒级，失去诊断意义。
            if gap <= Duration::from_millis(200) {
                read_intervals.record(gap);
            }
        }
        last_read_at = Some(read_now);
        window_reads += 1;
        bytes += payload.len() as u64;
        if packet.config {
            config_packets += 1;
        }
        if packet.key_frame {
            key_frames += 1;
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

        // Keep socket reads ahead of renderer backpressure without keeping a
        // stale compressed reference chain. The shared policy replays config
        // only with a new keyframe and never stalls the control writer.
        if let Err(error) = packet_tx.push(PacketMessage {
            config: packet.config,
            key: packet.key_frame,
            pts: packet.pts as i64,
            data: payload,
            queued_at: read_now,
        }) {
            return Err(take_fatal().unwrap_or_else(|| error.to_string()));
        }

        if last_stats.elapsed() >= Duration::from_secs(2) {
            let window_secs = last_stats.elapsed().as_secs_f64();
            let read_p95 = read_intervals.take_p95();
            let emit_avg_ms = take_emit_avg(&emit_cost);
            emit_stats(
                &app,
                width,
                height,
                packet_count,
                config_packets,
                key_frames,
                bytes,
                read_p95,
                emit_avg_ms,
                (window_reads as f64) / window_secs.max(0.001),
            );
            window_reads = 0;
            last_stats = Instant::now();
        }
    }

    session.control.close();
    emit_stats(
        &app,
        width,
        height,
        packet_count,
        config_packets,
        key_frames,
        bytes,
        read_intervals.take_p95(),
        take_emit_avg(&emit_cost),
        0.0,
    );
    diag_log(&format!(
        "STREAM END (video loop exited) packets={packet_count} cancel={}",
        session.is_cancelled()
    ));

    if session.is_cancelled() {
        Ok(())
    } else {
        Err("scrcpy video stream disconnected".into())
    }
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

/// 在 `parent` 的客户区 (x, y, width, height) 处创建视频覆盖层并初始化 D3D11
/// presenter。失败时销毁已创建的窗口。
///
/// 关键设计：必须是 **owned 顶层 popup** 而不是 WS_CHILD。WebView2 用
/// DirectComposition 渲染，会盖住同级的 WS_CHILD 交换链窗口（airspace 问题，
/// 表现为 Present 全部成功但画面黑屏）；owned popup 在 Z 序上恒定高于 owner，
/// 由 DWM 正常合成。移动跟随靠 parent 子类化（见 parent_subclass_proc）。
///
/// Returns the surface HWND as `isize` plus the live presenter.
fn create_surface_under(
    parent: HWND,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    presenter_slot: Arc<Mutex<Option<Box<dyn VideoPresenter>>>>,
    sessions: Arc<NativeSessions>,
) -> Result<(isize, D3d11Presenter), String> {
    ensure_class()?;
    let class_name = wide(CLASS_NAME);
    // 顶层窗口用屏幕坐标：把父窗客户区坐标换算过去。
    let (screen_x, screen_y) = unsafe {
        let mut point = POINT { x, y };
        ClientToScreen(parent, &mut point);
        (point.x, point.y)
    };
    let visibility = popup_visibility_flag();
    let visible_style = if visibility == SWP_SHOWWINDOW { WS_VISIBLE } else { 0 };
    let hwnd = unsafe {
        CreateWindowExW(
            video_surface_ex_style(),
            class_name.as_ptr(),
            std::ptr::null(),
            WS_POPUP | visible_style | WS_CLIPSIBLINGS | WS_CLIPCHILDREN,
            screen_x,
            screen_y,
            width as i32,
            height as i32,
            parent, // hwndOwner：owned popup，Z 序恒在 owner 之上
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
        if visibility == SWP_SHOWWINDOW {
            ShowWindow(hwnd, SW_SHOW);
        }
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            screen_x,
            screen_y,
            width as i32,
            height as i32,
            SWP_NOACTIVATE | visibility,
        );
    }
    install_parent_tracker(parent, hwnd, x, y, width, height, presenter_slot, sessions);
    let value = hwnd as isize;
    diag_log(&format!(
        "native surface created (owned popup): hwnd={value:#x} owner={:#x} ex_style={:#x} client_rect=({}, {}, {}, {}) screen=({}, {})",
        parent as isize,
        video_surface_ex_style(),
        x,
        y,
        width,
        height,
        screen_x,
        screen_y
    ));
    match D3d11Presenter::new(value, width, height) {
        Ok(presenter) => {
            diag_log(&format!(
                "native presenter initialized: hwnd={value:#x} {width}x{height}"
            ));
            Ok((value, presenter))
        }
        Err(error) => {
            diag_log(&format!(
                "native presenter init FAILED: hwnd={value:#x} {error}"
            ));
            uninstall_parent_tracker();
            unsafe {
                DestroyWindow(hwnd);
            }
            Err(error)
        }
    }
}

/// 当前存活 surface 的呈现方式；无 surface 时为 `None`。
/// 合成路径没有窗口，`state.hwnd` 恒为 None，存活标记只能用 presenter。
fn current_presenter_kind(state: &NativeSurfaceState) -> Option<PresenterKind> {
    lock_presenter_for_ui(&state.presenter, &state.sessions)
        .ok()
        .and_then(|guard| guard.as_ref().map(|presenter| presenter.kind()))
}

/// 合成创建路径（须跑在 UI 线程）：不建 popup 窗口、不装 parent tracker、
/// 不 arm SURFACE_INPUT——视频在主窗合成树的 video_visual 上，页面输入经
/// DOM 路径注入（spec 第 7 节），窗口跟随由 DWM 合成天然完成。
fn create_composition_surface(
    parent: isize,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> Result<D3d11Presenter, String> {
    let context = composition_shared::get()
        .ok_or_else(|| "合成树未建立（主窗未走 DirectComposition）".to_string())?;
    if context.parent_hwnd() != parent {
        return Err(format!(
            "合成树绑定在其他窗口: tree={:#x} parent={parent:#x}",
            context.parent_hwnd()
        ));
    }
    let mut presenter =
        D3d11Presenter::new_composition_on_device(context.d3d_device().clone(), width, height)?;
    presenter.attach()?;
    presenter.set_rect(x, y, width, height)?;
    context.commit()?;
    diag_log(&format!(
        "composition surface created: parent={parent:#x} rect=({x}, {y}, {width}, {height})"
    ));
    Ok(presenter)
}

/// 合成路径的移动/缩放：presenter 换尺寸，video_visual 换偏移与裁剪，
/// 统一在 UI 线程提交（合成树规则见 composition-shared crate 文档）。
fn composition_place(
    app: &AppHandle,
    state: &NativeSurfaceState,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> Result<(), String> {
    let presenter_slot = state.presenter.clone();
    let sessions = state.sessions.clone();
    run_on_ui_thread(app, move || {
        {
            let mut guard = lock_presenter_for_ui(&presenter_slot, &sessions)
                .map_err(|_| "presenter state lock failed".to_string())?;
            let presenter = guard
                .as_mut()
                .ok_or_else(|| "composition presenter missing".to_string())?;
            presenter.resize(width, height)?;
            presenter.set_rect(x, y, width, height)?;
        }
        composition_shared::commit()
    })
    .and_then(|inner| inner)
}

fn destroy_current(state: &NativeSurfaceState) -> bool {
    // Unpublish immediately; device and renderer worker joins are never done on UI.
    state.sessions.stop(None);
    if current_presenter_kind(state) == Some(PresenterKind::Composition) {
        // 合成分支：没有窗口，不 DestroyWindow、不卸 tracker。detach 摘掉
        // 交换链内容并提交，断连后即无残影。
        let presenter_slot = state.presenter.clone();
        let detach = move || {
            if let Ok(mut guard) = presenter_slot.lock() {
                if let Some(mut presenter) = guard.take() {
                    if let Err(error) = presenter.detach() {
                        diag_log(&format!("composition detach failed: {error}"));
                    }
                }
            }
            if let Err(error) = composition_shared::commit() {
                diag_log(&format!("composition detach commit failed: {error}"));
            }
        };
        let app = state.app.lock().ok().and_then(|guard| guard.clone());
        match app {
            Some(app) => {
                if let Err(error) = run_on_ui_thread(&app, detach) {
                    diag_log(&format!("composition detach dispatch failed: {error}"));
                }
            }
            None => detach(),
        }
        if let Ok(mut input) = SURFACE_INPUT.lock() {
            *input = None;
        }
        return true;
    }
    let value = {
        let mut guard = match state.hwnd.lock() {
            Ok(guard) => guard,
            Err(_) => return false,
        };
        match guard.take() {
            Some(value) => value,
            None => return false,
        }
    };
    if let Ok(mut presenter) = state.presenter.lock() {
        *presenter = None;
    }
    if let Ok(mut input) = SURFACE_INPUT.lock() {
        *input = None;
    }
    // DestroyWindow 只能由窗口所属线程执行；RemoveWindowSubclass 同理。
    // 覆盖层建在主线程，因此销毁也 marshal 回主线程。
    let destroy = move || {
        uninstall_parent_tracker();
        unsafe {
            DestroyWindow(hwnd_from_isize(value));
        }
    };
    let app = state.app.lock().ok().and_then(|guard| guard.clone());
    match app {
        Some(app) => {
            if let Err(error) = run_on_ui_thread(&app, destroy) {
                diag_log(&format!("surface destroy dispatch failed: {error}"));
            }
        }
        None => destroy(),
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
    if let Ok(mut app_slot) = state.app.lock() {
        *app_slot = Some(window.app_handle().clone());
    }

    let app = window.app_handle().clone();

    // 覆盖层复用：建窗 + D3D11 设备初始化是百毫秒级的重操作，投屏重启/断流
    // 重连时销毁重建会让整个应用卡顿。已有 surface 只更新位置尺寸，窗口与
    // presenter 全部保留。
    match current_presenter_kind(&state) {
        Some(PresenterKind::Composition) => {
            composition_place(&app, &state, x, y, width, height)?;
            set_fallback_reason(&state, None);
            let parent = parent_hwnd(&window).map(|value| value as isize).unwrap_or(0);
            return Ok(NativeSurfaceView {
                hwnd: 0,
                parent_hwnd: parent,
                width,
                height,
            });
        }
        Some(PresenterKind::Popup) => {
            if let Some(existing) = state.hwnd.lock().ok().and_then(|guard| *guard) {
                update_tracker_rect(x, y, width, height);
                if let Ok(guard) = TRACKER.lock() {
                    if let Some(tracker) = guard.as_ref() {
                        tracker.reposition();
                    }
                }
                if let Ok(mut presenter_guard) =
                    lock_presenter_for_ui(&state.presenter, &state.sessions)
                {
                    if let Some(presenter) = presenter_guard.as_mut() {
                        presenter.resize(width, height)?;
                    }
                }
                set_fallback_reason(&state, None);
                arm_surface_input(&state, &app);
                let parent = parent_hwnd(&window)
                    .map(|value| value as isize)
                    .unwrap_or(0);
                return Ok(NativeSurfaceView {
                    hwnd: existing,
                    parent_hwnd: parent,
                    width,
                    height,
                });
            }
        }
        None => {}
    }

    let mode = state
        .renderer_mode
        .lock()
        .map(|guard| *guard)
        .unwrap_or_default();

    // 回退链第一级（spec 第 4 节）：composition 模式下先试合成呈现，
    // 失败记录原因并继续走 popup；popup 再失败由前端落到 WebCodecs。
    if mode == RendererMode::NativeComposition {
        let create_window = window.clone();
        let created = run_on_ui_thread(&app, move || {
            let parent = parent_hwnd(&create_window)?;
            let presenter = create_composition_surface(parent as isize, x, y, width, height)?;
            Ok::<(isize, D3d11Presenter), String>((parent as isize, presenter))
        })
        .and_then(|inner| inner);
        match created {
            Ok((parent, presenter)) => {
                let mut guard = state
                    .presenter
                    .lock()
                    .map_err(|_| "presenter state lock failed".to_string())?;
                *guard = Some(Box::new(presenter));
                drop(guard);
                set_fallback_reason(&state, None);
                return Ok(NativeSurfaceView {
                    hwnd: 0,
                    parent_hwnd: parent,
                    width,
                    height,
                });
            }
            Err(error) => {
                diag_log(&format!(
                    "composition surface failed, falling back to popup: {error}"
                ));
                set_fallback_reason(
                    &state,
                    Some(&format!("{}: {error}", PresenterKind::Composition.label())),
                );
            }
        }
    }

    if let Err(error) = ensure_class() {
        set_fallback_reason(&state, Some(&error));
        return Err(error);
    }
    // 窗口必须建在主线程：HTTRANSPARENT 的输入穿透只对同线程窗口生效，
    // 且 tokio 工作线程没有消息泵，命中测试应答会拖住桌面输入路由。
    let create_window = window.clone();
    let create_presenter_slot = state.presenter.clone();
    let create_sessions = state.sessions.clone();
    let created = run_on_ui_thread(&app, move || {
        let parent = parent_hwnd(&create_window)?;
        let (value, presenter) = create_surface_under(
            parent,
            x,
            y,
            width,
            height,
            create_presenter_slot,
            create_sessions,
        )?;
        Ok::<(isize, isize, D3d11Presenter), String>((value, parent as isize, presenter))
    })
    .and_then(|inner| inner);
    let (value, parent, presenter) = match created {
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
        *presenter_guard = Some(Box::new(presenter));
    }
    let mut guard = state.hwnd.lock().map_err(|_| "surface state lock failed")?;
    *guard = Some(value);
    set_fallback_reason(&state, None);
    arm_surface_input(&state, &app);

    Ok(NativeSurfaceView {
        hwnd: value,
        parent_hwnd: parent,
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
    // 合成分支：无窗口可移动，`ResizeBuffers` + `set_rect` + UI 线程提交即可，
    // 跟随主窗移动由 DWM 合成天然完成。
    if current_presenter_kind(&state) == Some(PresenterKind::Composition) {
        let app = state
            .app
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
            .ok_or_else(|| "app handle unavailable".to_string())?;
        composition_place(&app, &state, x, y, width, height)?;
        return Ok(true);
    }
    // 顶层覆盖层用屏幕坐标：x/y 是主窗客户区坐标，由 tracker 换算并定位；
    // 同时更新 tracker rect，主窗后续移动时按新位置跟随。
    let moved = {
        let hwnd_exists = state
            .hwnd
            .lock()
            .map_err(|_| "surface state lock failed")?
            .is_some();
        if !hwnd_exists {
            return Ok(false);
        }
        update_tracker_rect(x, y, width, height);
        TRACKER
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().map(|tracker| tracker.reposition()))
            .is_some()
    };
    if let Ok(mut presenter) = lock_presenter_for_ui(&state.presenter, &state.sessions) {
        if let Some(presenter) = presenter.as_mut() {
            presenter.resize(width, height)?;
        }
    }
    Ok(moved)
}

/// 设置/关闭精简模式几何（物理像素）。开启时后端在主窗 WM_SIZE 中按
/// 常量布局 + 视频宽高比同步重算覆盖层矩形（见 CompactLayout 注释）；
/// 完整模式、zoom≠1 或 WebCodecs/合成路径下传 enabled=false 关闭。
/// titlebar_h / rail_w / footer_h 由前端实测（含页面 zoom 与 DPI 换算，
/// 反馈栏隐藏时 footer_h=0），避免 CSS 常量漂移导致前后端计算不一致。
#[tauri::command]
pub fn device_console_set_compact_layout(
    state: tauri::State<'_, NativeSurfaceState>,
    enabled: bool,
    titlebar_h: i32,
    rail_w: i32,
    footer_h: i32,
) -> Result<bool, String> {
    diag_log(&format!(
        "COMPACT_LAYOUT set: enabled={enabled} titlebar_h={titlebar_h} rail_w={rail_w} footer_h={footer_h}"
    ));
    if let Ok(mut guard) = COMPACT_LAYOUT.lock() {
        *guard = if enabled {
            Some((
                CompactLayout {
                    titlebar_h,
                    rail_w,
                    footer_h,
                },
                Arc::downgrade(&state.sessions),
            ))
        } else {
            None
        };
    }
    // 立即重算一次，不等下一次 WM_SIZE；无覆盖层或矩形未变时是空操作。
    if enabled {
        apply_compact_layout();
    }
    Ok(true)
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
    request_id: String,
    binary_video: Option<bool>,
) -> Result<NativeStreamView, String> {
    start_native_scrcpy(app, &state, serial, server_path, Some(request_id), binary_video == Some(true))
}

/// One request/response in flight per Web mirror. No push queue or explicit
/// acknowledgements; the consumer asks again only after processing this batch.
#[tauri::command]
pub async fn device_console_read_web_video(
    state: tauri::State<'_, NativeSurfaceState>,
    request_id: String,
    read_index: u64,
) -> Result<tauri::ipc::Response, String> {
    let Some(session) = state.sessions.current()
        .filter(|s| s.id.request_id == request_id && !s.is_cancelled())
    else {
        return Ok(tauri::ipc::Response::new(vec![0u8]));
    };
    let bytes = tauri::async_runtime::spawn_blocking(move || -> Result<Vec<u8>, String> {
        let rx = session.web_reader.get().ok_or("Web binary video is not enabled")?;
        let claim = session.web_read_cursor.claim(read_index)?;
        if session.is_cancelled() {
            return Ok(vec![0]);
        }
        let body = rx.pull_batch(Duration::from_millis(250), 4, 512 * 1024, |packet| {
            session.web_delivered.fetch_add(1, Ordering::Relaxed);
            if !packet.config {
                session.web_queue_delay.record(packet.queued_at.elapsed());
            }
        })?;
        if session.is_cancelled() {
            return Ok(vec![0]);
        }
        claim.advance()?;
        Ok(body)
    })
    .await
    .map_err(|error| format!("Web video read worker: {error}"))??;
    Ok(tauri::ipc::Response::new(bytes))
}

/// Internal startup probe has no frontend request ID.
pub fn start_native_scrcpy_diagnostic(
    app: AppHandle,
    state: tauri::State<'_, NativeSurfaceState>,
    serial: String,
    server_path: String,
) -> Result<NativeStreamView, String> {
    start_native_scrcpy(app, &state, serial, server_path, None, false)
}

fn start_native_scrcpy(
    app: AppHandle,
    state: &NativeSurfaceState,
    serial: String,
    server_path: String,
    request_id: Option<String>,
    binary_video: bool,
) -> Result<NativeStreamView, String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("system clock error: {error}"))?
        .as_nanos();
    let scid = format!("{:08x}", (nanos as u32) & 0x7fff_ffff);
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|error| format!("bind local video port failed: {error}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|error| format!("set listener nonblocking failed: {error}"))?;
    let port = listener
        .local_addr()
        .map_err(|error| format!("local_addr failed: {error}"))?
        .port();
    let profile = effective_video_profile(&app, Some(&serial));
    let session = Arc::new(NativeStreamHandle::new(
        request_id.unwrap_or_else(|| format!("diagnostic:{scid}")),
        scid.clone(),
        serial.clone(),
        profile,
    ));
    let stream_session = session.clone();
    let presenter = state.presenter.clone();
    let reason = state.fallback_reason.clone();
    let configured_mode = state
        .renderer_mode
        .lock()
        .map(|guard| *guard)
        .unwrap_or_default();
    let web_binary = binary_video
        && !uses_native_pipeline(configured_mode)
        && std::env::var("SLATE_WEB_VIDEO_LEGACY").ok().as_deref() != Some("1");
    let (packet_tx, packet_rx) = video_packet_queue::channel(VIDEO_QUEUE_LIMITS);
    let packet_rx = Arc::new(packet_rx);
    if web_binary {
        let _ = session.web_reader.set(packet_rx.clone());
    }

    state.sessions.start(session, move || {
        // This lock may wait for the surface. Do it on the serial worker, not in start().
        let has_presenter = presenter.lock().map(|guard| guard.is_some()).unwrap_or(false);
        if stream_session.is_cancelled() {
            return;
        }
        let mode = if uses_native_pipeline(configured_mode) && !has_presenter {
            if let Ok(mut reason) = reason.lock() {
                *reason = Some("native surface missing".to_string());
            }
            RendererMode::WebCodecsFallback
        } else {
            configured_mode
        };
        diag_log(&format!("RENDERER configured={configured_mode:?} has_presenter={has_presenter} -> stream_mode={mode:?}"));
        if let Err(error) = run_native_stream(
            app.clone(), server_path, port, mode, presenter, listener, &stream_session,
            (packet_tx, packet_rx),
        ) {
            diag_log(&format!("STREAM FAILED: {error}"));
            eprintln!("native scrcpy stream stopped: {error}");
            emit_native_error(&app, &stream_session, &error);
        }
    })?;

    Ok(NativeStreamView {
        serial,
        scid,
        port,
        width: 0,
        height: 0,
        web_binary,
        profile,
    })
}

#[tauri::command]
pub fn device_console_stop_native_scrcpy(
    state: tauri::State<'_, NativeSurfaceState>,
    request_id: Option<String>,
) -> Result<bool, String> {
    Ok(state.sessions.stop(request_id.as_deref()))
}

/// Resolve once before input. The returned handle pins every write to this
/// exact session even if the caller reuses a GUI request ID on replacement.
pub(crate) fn native_input(state: &NativeSurfaceState, serial: &str) -> Option<NativeInput> {
    let session = state.sessions.current()?;
    if session.serial != serial || session.is_cancelled() {
        return None;
    }
    if !session.control.is_open() || session.is_cancelled() {
        return None;
    }
    let epoch = session.input_epoch.load(Ordering::Acquire);
    let token = session.geometry_token(epoch);
    Some(NativeInput(session, epoch, token))
}

/// Read the dimensions, socket readiness and encoder profile from one target session.
pub(crate) fn native_mirror_dimensions(
    state: &NativeSurfaceState,
    serial: &str,
) -> (Option<(u32, u32)>, bool, Option<String>, Option<VideoProfile>) {
    let Some(session) = state.sessions.current().filter(|session| session.serial == serial) else {
        return (None, false, None, None);
    };
    let size = session.video_size();
    let ready = session.control.is_open();
    if session.is_cancelled() {
        (None, false, None, None)
    } else {
        let token = ready.then(|| session.geometry_token(session.input_epoch.load(Ordering::Acquire)));
        (size, ready, token, Some(session.video_profile))
    }
}

pub(crate) struct NativeInput(Arc<NativeStreamHandle>, u64, String);

impl NativeInput {
    pub(crate) fn size(&self) -> Option<(u32, u32)> {
        self.0.video_size()
    }

    pub(crate) fn token(&self) -> &str {
        &self.2
    }

    pub(crate) fn gesture(&self, size: (u32, u32)) -> Result<McpGesture<'_>, String> {
        let session = self.0.clone();
        let epoch = self.1;
        self.0.with_control(move |control| {
            if !session.matches_geometry(size, epoch) {
                return Err("native mirror geometry changed before gesture".into());
            }
            control.begin_mcp_gesture()
        })?;
        Ok(McpGesture { session: &self.0, size, epoch })
    }

    pub(crate) fn scroll(
        &self, (x, y): (i32, i32), (hscroll, vscroll): (i32, i32), size: (u32, u32),
    ) -> Result<bool, String> {
        let session = self.0.clone();
        let epoch = self.1;
        self.0.dispatch_control(true, None, move |control| {
            if !session.matches_geometry(size, epoch) {
                return Err("native mirror geometry changed before scroll".into());
            }
            control.send_idle(&inject_scroll(
                x, y, size.0 as u16, size.1 as u16, hscroll, vscroll, BUTTON_NONE,
            ))
        })
    }

    pub(crate) fn key(&self, keycode: i32) -> Result<bool, String> {
        self.0.dispatch_control(true, None, move |control| {
            control.ensure_idle()?;
            control.tap_key(keycode, 0)
        })
    }

    pub(crate) fn text(&self, text: &str) -> Result<bool, String> {
        self.message(text_message(text)?)
    }

    pub(crate) fn screen_power(&self, on: bool) -> Result<bool, String> {
        self.message(set_screen_power_mode(on))
    }

    pub(crate) fn rotate(&self) -> Result<bool, String> {
        self.message(rotate_device())
    }

    fn message(&self, message: impl AsRef<[u8]> + Send + 'static) -> Result<bool, String> {
        self.0.dispatch_control(true, None, move |control| control.send_idle(message.as_ref()))
    }
}

/// Reserved on the writer for the entire gesture, including sleeps on the IPC
/// thread. The writer itself never waits on a gesture lock or timer.
pub(crate) struct McpGesture<'a> {
    session: &'a Arc<NativeStreamHandle>,
    size: (u32, u32),
    epoch: u64,
}

impl McpGesture<'_> {
    pub(crate) fn touch(&self, action: &str, (x, y): (i32, i32), id: i64) -> Result<(), String> {
        let action = touch_action(action)?;
        let position = TouchPosition { x, y, size: self.size };
        let session = self.session.clone();
        let epoch = self.epoch;
        self.session.with_control(move |control| {
            if !session.matches_geometry(position.size, epoch) {
                return Err("native mirror geometry changed during gesture".into());
            }
            if !control.touch(TouchSource::Mcp, action, id, position)? {
                return Err("invalid MCP gesture touch sequence".into());
            }
            Ok(())
        })
    }
}

impl Drop for McpGesture<'_> {
    fn drop(&mut self) {
        // On cancellation a closed queue refuses the request; writer teardown
        // releases every delivered DOWN still active on the old socket.
        let _ = self.session.with_control(SessionControl::finish_mcp_gesture);
    }
}

fn current_session(
    state: &NativeSurfaceState,
    expected: Option<&str>,
) -> Result<Arc<NativeStreamHandle>, String> {
    state
        .sessions
        .current_for_input(expected)?
        .ok_or_else(|| "no active native mirror session".to_string())
}

#[tauri::command]
pub fn device_console_native_touch(
    state: tauri::State<'_, NativeSurfaceState>,
    action: String,
    x: i32,
    y: i32,
    pointer_id: i64,
    request_id: Option<String>,
) -> Result<bool, String> {
    send_native_touch(&state, &action, (x, y), pointer_id, request_id.as_deref(), false)
}

pub(crate) fn native_touch_blocking(
    state: tauri::State<'_, NativeSurfaceState>,
    action: String,
    x: i32,
    y: i32,
    pointer_id: i64,
    request_id: Option<String>,
) -> Result<bool, String> {
    send_native_touch(&state, &action, (x, y), pointer_id, request_id.as_deref(), true)
}

fn touch_action(action: &str) -> Result<u8, String> {
    match action {
        "down" => Ok(ACTION_DOWN),
        "move" => Ok(ACTION_MOVE),
        "up" => Ok(ACTION_UP),
        other => Err(format!("unsupported touch action: {other}")),
    }
}

fn send_native_touch(
    state: &NativeSurfaceState,
    action: &str,
    (x, y): (i32, i32),
    pointer_id: i64,
    request_id: Option<&str>,
    wait_for_write: bool,
) -> Result<bool, String> {
    let session = current_session(state, request_id)?;
    let size = session
        .video_size()
        .ok_or_else(|| "video size is not available".to_string())?;
    let action = touch_action(action)?;
    let operation = move |control: &mut SessionControl| {
        control.touch(TouchSource::Web, action, pointer_id, TouchPosition { x, y, size })
    };
    if wait_for_write {
        session.with_control(operation)
    } else {
        let move_pointer = (action == ACTION_MOVE && pointer_id != SURFACE_MOVE_QUEUE_KEY)
            .then_some(pointer_id);
        session.dispatch_control(false, move_pointer, move |control| {
            operation(control).map(|_| ())
        })
    }
}

#[tauri::command]
pub fn device_console_native_key(
    state: tauri::State<'_, NativeSurfaceState>,
    action: String,
    keycode: i32,
    meta_state: i32,
    request_id: Option<String>,
) -> Result<bool, String> {
    send_native_key(&state, action, keycode, meta_state, request_id.as_deref(), false)
}

pub(crate) fn native_key_blocking(
    state: tauri::State<'_, NativeSurfaceState>,
    action: String,
    keycode: i32,
    meta_state: i32,
    request_id: Option<String>,
) -> Result<bool, String> {
    send_native_key(&state, action, keycode, meta_state, request_id.as_deref(), true)
}

fn send_native_key(
    state: &NativeSurfaceState,
    action: String,
    keycode: i32,
    meta_state: i32,
    request_id: Option<&str>,
    wait_for_write: bool,
) -> Result<bool, String> {
    let action = match action.as_str() {
        "down" => Some(ACTION_DOWN),
        "up" => Some(ACTION_UP),
        "tap" => None,
        other => return Err(format!("unsupported key action: {other}")),
    };
    current_session(state, request_id)?.dispatch_control(wait_for_write, None, move |control| {
        if action != Some(ACTION_UP) {
            control.ensure_idle()?;
        }
        match action {
            Some(edge) => control.key(edge, keycode, meta_state),
            None => control.tap_key(keycode, meta_state),
        }
    })
}

fn text_requires_paste(text: &str) -> bool {
    // 仅可打印 ASCII（0x20..=0x7e）能走 INJECT_TEXT；换行/制表符/中文等 server
    // 无法映射，会抛异常并关闭控制通道，必须走剪贴板粘贴（与 Cove 一致）。
    !text.bytes().all(|byte| (0x20..=0x7e).contains(&byte))
}

#[tauri::command]
pub fn device_console_native_text(
    state: tauri::State<'_, NativeSurfaceState>,
    text: String,
    request_id: Option<String>,
) -> Result<bool, String> {
    send_native_text(&state, text, request_id.as_deref(), false)
}

pub(crate) fn native_text_blocking(
    state: tauri::State<'_, NativeSurfaceState>,
    text: String,
    request_id: Option<String>,
) -> Result<bool, String> {
    send_native_text(&state, text, request_id.as_deref(), true)
}

fn send_native_text(
    state: &NativeSurfaceState,
    text: String,
    request_id: Option<&str>,
    wait_for_write: bool,
) -> Result<bool, String> {
    send_control_message(state, request_id, text_message(&text)?, wait_for_write)
}

fn text_message(text: &str) -> Result<Vec<u8>, String> {
    if text.is_empty() || text.len() > 300 {
        return Err("text must be 1..300 bytes".to_string());
    }
    Ok(if text_requires_paste(text) {
        set_clipboard(text, true)
    } else {
        inject_text(text)
    })
}

#[tauri::command]
pub fn device_console_native_scroll(
    state: tauri::State<'_, NativeSurfaceState>,
    x: i32,
    y: i32,
    hscroll: i32,
    vscroll: i32,
    request_id: Option<String>,
) -> Result<bool, String> {
    send_native_scroll(&state, (x, y), (hscroll, vscroll), request_id.as_deref())
}

fn send_native_scroll(
    state: &NativeSurfaceState,
    (x, y): (i32, i32),
    (hscroll, vscroll): (i32, i32),
    request_id: Option<&str>,
) -> Result<bool, String> {
    let session = current_session(state, request_id)?;
    let (width, height) = session
        .video_size()
        .ok_or_else(|| "video size is not available".to_string())?;
    let message = inject_scroll(
        x,
        y,
        width as u16,
        height as u16,
        hscroll,
        vscroll,
        BUTTON_NONE,
    );
    session.dispatch_control(false, None, move |control| control.send_idle(&message))
}

fn send_control_message(
    state: &NativeSurfaceState,
    request_id: Option<&str>,
    message: impl AsRef<[u8]> + Send + 'static,
    wait_for_write: bool,
) -> Result<bool, String> {
    current_session(state, request_id)?.dispatch_control(wait_for_write, None, move |control| {
        control.send_idle(message.as_ref())
    })
}

#[tauri::command]
pub fn device_console_expand_panel(
    state: tauri::State<'_, NativeSurfaceState>,
    kind: String,
    request_id: Option<String>,
) -> Result<bool, String> {
    let message: Vec<u8> = match kind.as_str() {
        "notification" => expand_notification_panel().to_vec(),
        "settings" => expand_settings_panel().to_vec(),
        "collapse" => collapse_panels().to_vec(),
        other => return Err(format!("unsupported panel kind: {other}")),
    };
    send_control_message(&state, request_id.as_deref(), message, false)
}

#[tauri::command]
pub fn device_console_set_screen_power(
    state: tauri::State<'_, NativeSurfaceState>,
    on: bool,
    request_id: Option<String>,
) -> Result<bool, String> {
    send_control_message(&state, request_id.as_deref(), set_screen_power_mode(on), false)
}

#[tauri::command]
pub fn device_console_rotate_device(
    state: tauri::State<'_, NativeSurfaceState>,
    request_id: Option<String>,
) -> Result<bool, String> {
    send_control_message(&state, request_id.as_deref(), rotate_device(), false)
}

#[tauri::command]
pub fn device_console_get_clipboard(
    state: tauri::State<'_, NativeSurfaceState>,
    request_id: Option<String>,
) -> Result<bool, String> {
    // 触发设备把当前剪贴板发回（device->host 消息），并先模拟一次复制。
    let message = get_clipboard(COPY_KEY_COPY);
    send_control_message(&state, request_id.as_deref(), message, false)
}

#[tauri::command]
pub fn device_console_native_release_inputs(
    state: tauri::State<'_, NativeSurfaceState>,
    request_id: Option<String>,
) -> Result<bool, String> {
    let Some(session) = state.sessions.current_for_input(request_id.as_deref())? else {
        return Ok(false);
    };
    session.dispatch_control(false, None, |control| control.release_inputs(true))
}

/// 当前生效的启动模式（设置文件优先，其次环境变量），供设置面板回显。
#[tauri::command]
pub fn device_console_get_renderer_preference() -> String {
    match effective_renderer_value().as_deref() {
        Some("composition") => "composition",
        _ => "web",
    }
    .to_string()
}

/// 设置面板：持久化渲染模式选择，下次启动生效（合成树只能在进程启动时建立）。
#[tauri::command]
pub fn device_console_set_renderer_preference(mode: String) -> Result<(), String> {
    let value = match mode.as_str() {
        "web" => "web",
        "composition" => "composition",
        _ => return Err(format!("unsupported renderer preference: {mode}")),
    };
    std::fs::write(renderer_preference_path(), value)
        .map_err(|error| format!("保存渲染模式设置失败: {error}"))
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

/// 标题栏拖动请求。合成模式下鼠标消息不进主窗（WebView2 有自己的输入目标），
/// Windows 模态拖动自然失效；这里按住左键期间直接轮询光标并移动主窗。
/// 返回 true 表示已接管，否则前端走 tao startDragging。
#[tauri::command]
pub fn device_console_report_drag(app: AppHandle) -> bool {
    diag_log("DRAG request from titlebar");
    // 不依赖合成树是否建好：WebView2 首屏初始化期间点击尚未进入 DOM，
    // 一旦进入 DOM 就能立即走这条原生移窗路径，不再走 tao 的模态拖动。
    let Some(window) = app.get_webview_window("main") else {
        return false;
    };
    let Ok(hwnd) = window.hwnd() else {
        return false;
    };
    let hwnd_raw = hwnd.0 as isize;
    std::thread::spawn(move || {
        let hwnd = hwnd_raw as HWND;
        unsafe {
            let mut start = POINT::default();
            let mut rect = RECT::default();
            if GetCursorPos(&mut start) == 0 || GetWindowRect(hwnd, &mut rect) == 0 {
                return;
            }
            let (start_x, start_y) = (start.x, start.y);
            let (win_x, win_y) = (rect.left, rect.top);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while std::time::Instant::now() < deadline
                && (GetAsyncKeyState(VK_LBUTTON as i32) as u16 & 0x8000) != 0
            {
                let mut cursor = POINT::default();
                if GetCursorPos(&mut cursor) != 0 {
                    let _ = SetWindowPos(
                        hwnd,
                        std::ptr::null_mut(),
                        win_x + cursor.x - start_x,
                        win_y + cursor.y - start_y,
                        0,
                        0,
                        0x0001 | 0x0004 | 0x0010, // SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE
                    );
                }
                std::thread::sleep(std::time::Duration::from_millis(8));
            }
        }
    });
    true
}

#[tauri::command]
pub fn device_console_set_renderer_mode(
    state: tauri::State<'_, NativeSurfaceState>,
    mode: RendererMode,
) -> Result<RendererMode, String> {
    diag_log(&format!("RENDERER set_renderer_mode({mode:?})"));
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
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    };

    fn test_session(request_id: &str, scid: &str) -> NativeStreamHandle {
        NativeStreamHandle::new(request_id.into(), scid.into(), "device-a".into(), VideoProfile::default())
    }

    #[test]
    fn native_input_requires_the_target_device_and_ready_control() {
        let state = NativeSurfaceState::default();
        assert!(native_input(&state, "device-a").is_none());

        let session = Arc::new(NativeStreamHandle::new(
            "request-a".into(),
            "11111111".into(),
            "device-a".into(),
            VideoProfile::default(),
        ));
        state.sessions.0.lock().unwrap().current = Some(session.clone());
        assert!(native_input(&state, "device-a").is_none());

        session.control.open().unwrap();
        assert!(native_input(&state, "device-b").is_none());
        assert!(Arc::ptr_eq(&native_input(&state, "device-a").unwrap().0, &session));

        // An already-snapshotted handle may still own its socket during cleanup.
        session.cancel.store(true, Ordering::Release);
        assert!(native_input(&state, "device-a").is_none());
    }

    #[test]
    fn mirror_dimensions_cannot_leak_to_another_target_or_stopped_session() {
        let state = NativeSurfaceState::default();
        let profile = VideoProfile { max_size: 1600, max_fps: 60.0, ..VideoProfile::default() };
        let session = Arc::new(NativeStreamHandle::new("gui:a".into(), "11111111".into(), "device-a".into(), profile));
        state.sessions.0.lock().unwrap().current = Some(session.clone());
        assert_eq!(native_mirror_dimensions(&state, "device-a"), (None, false, None, Some(profile)));

        *session.video_size.lock().unwrap() = Some((1280, 720));
        assert_eq!(native_mirror_dimensions(&state, "device-a"), (Some((1280, 720)), false, None, Some(profile)));
        session.control.open().unwrap();
        assert_eq!(native_mirror_dimensions(&state, "device-b"), (None, false, None, None));
        assert_eq!(native_mirror_dimensions(&state, "device-a"),
            (Some((1280, 720)), true, Some(session.geometry_token(0)), Some(profile)));
        assert!(state.sessions.stop(Some("gui:a")));
        assert_eq!(native_mirror_dimensions(&state, "device-a"), (None, false, None, None));
    }

    #[test]
    fn encoder_boundary_invalidates_old_mcp_coordinates_even_at_same_dimensions() {
        let (state, session, mut peer, writer) = input_test_writer();
        let old = native_input(&state, "device-a").unwrap();
        let size = old.size().unwrap();
        let gesture = old.gesture(size).unwrap();
        session.input_epoch.fetch_add(1, Ordering::AcqRel);
        let new = native_input(&state, "device-a").unwrap();
        assert_eq!(new.size(), Some(size));
        assert_ne!(old.token(), new.token());
        assert_eq!(native_mirror_dimensions(&state, "device-a").2.as_deref(), Some(new.token()));
        assert!(gesture.touch("down", (10, 10), 1).is_err());
        drop(gesture);
        assert!(old.gesture(size).is_err());
        assert!(new.gesture(size).is_ok());
        session.control.close();
        writer.join().unwrap().unwrap();
        let mut bytes = Vec::new();
        peer.read_to_end(&mut bytes).unwrap();
        assert!(bytes.is_empty());
    }

    #[test]
    fn gui_input_rejects_a_previous_requests_id_before_resolving_control() {
        let state = NativeSurfaceState::default();
        let new = Arc::new(test_session("gui:new", "22222222"));
        state.sessions.0.lock().unwrap().current = Some(new.clone());

        assert!(current_session(&state, Some("gui:old")).is_err());
        assert!(Arc::ptr_eq(
            &current_session(&state, Some("gui:new")).unwrap(),
            &new,
        ));
        assert!(Arc::ptr_eq(&current_session(&state, None).unwrap(), &new));
        assert!(state.sessions.stop(Some("gui:new")));
        assert!(current_session(&state, Some("gui:new")).is_err());
    }

    fn input_test_writer() -> (
        NativeSurfaceState, Arc<NativeStreamHandle>, TcpStream, thread::JoinHandle<Result<(), String>>,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let socket = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (peer, _) = listener.accept().unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        let state = NativeSurfaceState::default();
        let session = Arc::new(test_session("gesture", "11111111"));
        state.sessions.0.lock().unwrap().current = Some(session.clone());
        *session.video_size.lock().unwrap() = Some((640, 480));
        session.control.open().unwrap();
        let writer_session = session.clone();
        let writer = thread::spawn(move || writer_session.run_control_writer(socket, (640, 480)));
        (state, session, peer, writer)
    }

    fn test_popup_hwnd() -> HWND {
        ensure_class().unwrap();
        let hwnd = unsafe {
            CreateWindowExW(
                video_surface_ex_style(), wide(CLASS_NAME).as_ptr(), std::ptr::null(),
                WS_POPUP, 0, 0, 64, 64, std::ptr::null_mut(), std::ptr::null_mut(),
                GetModuleHandleW(std::ptr::null()), std::ptr::null(),
            )
        };
        assert!(!hwnd.is_null());
        hwnd
    }

    #[test]
    fn popup_cancel_mode_releases_touch_without_waiting_for_mouse_up() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus;
        use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_CANCELMODE};

        let (state, session, mut peer, writer) = input_test_writer();
        session.native_frame_presented.store(true, Ordering::Release);
        let hwnd = test_popup_hwnd();
        let focus = unsafe { GetFocus() };
        surface_begin_drag(hwnd, session.clone(), (16, 16));
        let captured_without_focus_change = unsafe { GetCapture() == hwnd && GetFocus() == focus };
        unsafe {
            SendMessageW(hwnd, WM_CANCELMODE, 0, 0);
            SendMessageW(hwnd, WM_LBUTTONUP, 0, 0); // Late: must not emit another UP.
        }
        let capture_released = unsafe { GetCapture().is_null() && GetFocus() == focus };
        let input = native_input(&state, "device-a").unwrap();
        // A writer barrier checks ownership before session teardown could help.
        let can_start_mcp = input.gesture((640, 480)).is_ok();
        unsafe { DestroyWindow(hwnd) };
        session.control.close();
        writer.join().unwrap().unwrap();
        let mut bytes = Vec::new();
        peer.read_to_end(&mut bytes).unwrap();
        assert!(captured_without_focus_change, "NOACTIVATE popup should take thread capture without taking focus");
        assert!(capture_released);
        assert!(can_start_mcp, "a cancelled popup drag must not hold writer ownership");
        assert_eq!(bytes.len(), 64);
        assert_eq!(bytes[1], ACTION_DOWN);
        assert_eq!(bytes[33], ACTION_UP);
    }

    #[test]
    fn popup_outside_up_and_capture_loss_finish_the_original_drag_only() {
        use windows_sys::Win32::UI::WindowsAndMessaging::SendMessageW;

        let (state, session, mut peer, writer) = input_test_writer();
        session.native_frame_presented.store(true, Ordering::Release);
        let hwnd = test_popup_hwnd();
        let other = test_popup_hwnd();
        let input = native_input(&state, "device-a").unwrap();

        surface_begin_drag(hwnd, session.clone(), (16, 16));
        // x = -2, y = 80: both outside the 64x64 popup.
        let outside = ((80isize) << 16) | 0xfffe;
        unsafe {
            SendMessageW(hwnd, WM_MOUSEMOVE, 0, outside);
            SendMessageW(hwnd, WM_LBUTTONUP, 0, outside);
        }
        let can_start_after_outside_up = input.gesture((640, 480)).is_ok();

        surface_begin_drag(hwnd, session.clone(), (32, 32));
        // Simulate unpublishing the mirror before capture changes. Clean-up
        // must use the original writer, not look up whatever is current.
        state.sessions.0.lock().unwrap().current = None;
        let other_keeps_capture = unsafe {
            SetCapture(other); // Synchronously sends WM_CAPTURECHANGED to hwnd.
            SendMessageW(hwnd, WM_LBUTTONUP, 0, outside);
            GetCapture() == other
        };
        let can_start_after_capture_loss = input.gesture((640, 480)).is_ok();
        unsafe {
            ReleaseCapture();
            DestroyWindow(other);
            DestroyWindow(hwnd);
        }
        session.control.close();
        writer.join().unwrap().unwrap();
        let mut bytes = Vec::new();
        peer.read_to_end(&mut bytes).unwrap();
        assert!(other_keeps_capture);
        assert!(can_start_after_outside_up && can_start_after_capture_loss);
        let wire = |action, x, y, pressure, action_btn, buttons| {
            inject_touch(action, SURFACE_POINTER_ID, x, y, 640, 480, pressure, action_btn, buttons)
        };
        assert_eq!(bytes, [
            wire(ACTION_DOWN, 160, 120, 0xffff, BUTTON_PRIMARY, BUTTON_PRIMARY),
            wire(ACTION_MOVE, 0, 472, 0xffff, 0, BUTTON_PRIMARY),
            wire(ACTION_UP, 0, 472, 0, 0, 0),
            wire(ACTION_DOWN, 320, 240, 0xffff, BUTTON_PRIMARY, BUTTON_PRIMARY),
            wire(ACTION_UP, 320, 240, 0, 0, 0),
        ].concat());
    }

    #[test]
    fn popup_watchdog_handles_a_missed_up_without_releasing_mcp_touches() {
        let (state, session, mut peer, writer) = input_test_writer();
        session.native_frame_presented.store(true, Ordering::Release);
        let hwnd = test_popup_hwnd();
        let input = native_input(&state, "device-a").unwrap();
        surface_begin_drag(hwnd, session.clone(), (16, 16));
        surface_watch_drag(hwnd, true);
        let was_busy_while_held = input.gesture((640, 480)).is_err();
        surface_watch_drag(hwnd, false); // No WM_LBUTTONUP reached the popup.
        let gesture = input.gesture((640, 480)).unwrap();
        gesture.touch("down", (36, 48), SURFACE_POINTER_ID).unwrap();

        // A queued popup DOWN can lose to MCP on the writer, so its later
        // release must filter by source even though the wire ID is the same.
        surface_begin_drag(hwnd, session.clone(), (32, 32));
        surface_watch_drag(hwnd, false);
        let mcp_up = gesture.touch("up", (36, 48), SURFACE_POINTER_ID);
        drop(gesture);
        unsafe { DestroyWindow(hwnd) };
        session.control.close();
        writer.join().unwrap().unwrap();
        let mut bytes = Vec::new();
        peer.read_to_end(&mut bytes).unwrap();
        assert!(was_busy_while_held);
        mcp_up.unwrap();
        assert_eq!(bytes, [
            inject_touch(ACTION_DOWN, SURFACE_POINTER_ID, 160, 120, 640, 480,
                0xffff, BUTTON_PRIMARY, BUTTON_PRIMARY),
            inject_touch(ACTION_UP, SURFACE_POINTER_ID, 160, 120, 640, 480, 0, 0, 0),
            inject_touch(ACTION_DOWN, SURFACE_POINTER_ID, 36, 48, 640, 480, 0xffff, 0, 0),
            inject_touch(ACTION_UP, SURFACE_POINTER_ID, 36, 48, 640, 480, 0, 0, 0),
        ].concat());
    }

    #[test]
    fn control_writes_both_downs_before_either_finger_is_released() {
        let (state, session, mut peer, writer) = input_test_writer();
        let edges = [
            ("down", ACTION_DOWN, 1, 200), ("down", ACTION_DOWN, 2, 400),
            ("move", ACTION_MOVE, 1, 150), ("move", ACTION_MOVE, 2, 450),
            ("up", ACTION_UP, 1, 150), ("up", ACTION_UP, 2, 450),
        ];
        let input = native_input(&state, "device-a").unwrap();
        let gesture = input.gesture((640, 480)).unwrap();
        for (action, _, pointer, x) in edges {
            gesture.touch(action, (x, 240), pointer).unwrap();
        }
        drop(gesture);
        session.control.close();
        writer.join().unwrap().unwrap();
        let mut bytes = Vec::new();
        peer.read_to_end(&mut bytes).unwrap();
        let expected: Vec<_> = edges.into_iter().flat_map(|(_, action, id, x)| {
            inject_touch(action, id, x, 240, 640, 480,
                if action == ACTION_UP { 0 } else { 0xffff }, 0, 0)
        }).collect();
        assert_eq!(bytes, expected, "pinch must put both pointers down before moving either");
    }

    #[test]
    fn local_and_mcp_gestures_cannot_steal_or_release_each_others_touches() {
        let (state, session, mut peer, writer) = input_test_writer();
        let input = native_input(&state, "device-a").unwrap();
        let size = (640, 480);
        let web = |action, id| send_native_touch(&state, action, (20, 30), id, Some("gesture"), false).unwrap();
        let surface = |action| {
            session.post_control(None, move |control| {
                control.touch(TouchSource::Surface, action, 1, TouchPosition { x: 1, y: 2, size })
                    .map(|_| ())
            }).unwrap();
        };
        web("move", 1); // orphan
        web("down", 1);
        web("down", 2); // minimal single-pointer GUI, not a second local owner
        surface(ACTION_UP); // same wire ID, wrong source
        assert!(input.gesture(size).err().unwrap().contains("busy"));
        web("up", 1);
        web("up", 1); // duplicate
        let gesture = input.gesture(size).unwrap();
        let _ = session.with_control(|_| Ok(())).unwrap(); // writer is free during reservation
        assert!(input.gesture(size).err().unwrap().contains("busy"));
        web("down", 1); // held off even before MCP's first DOWN
        gesture.touch("down", (30, 40), 1).unwrap();
        surface(ACTION_DOWN);
        web("up", 1);
        session.post_control(None, |control| control.release_inputs(true)).unwrap(); // GUI blur
        assert!(input.key(4).err().unwrap().contains("busy"));
        gesture.touch("up", (30, 40), 1).unwrap();
        assert!(gesture.touch("up", (30, 40), 1).is_err());
        drop(gesture);
        surface(ACTION_UP); // its DOWN was rejected
        session.with_control(|_| Ok(())).unwrap();
        session.control.close();
        writer.join().unwrap().unwrap();
        let mut bytes = Vec::new();
        peer.read_to_end(&mut bytes).unwrap();
        let expected: Vec<_> = [(ACTION_DOWN, 20, 30), (ACTION_UP, 20, 30),
            (ACTION_DOWN, 30, 40), (ACTION_UP, 30, 40)].into_iter().flat_map(|(action, x, y)| {
            inject_touch(action, 1, x, y, 640, 480,
                if action == ACTION_UP { 0 } else { 0xffff }, 0, 0)
        }).collect();
        assert_eq!(bytes, expected);
    }

    #[test]
    fn cancelling_a_pinch_releases_each_active_finger_on_the_old_writer_only() {
        let (state, old, mut peer, writer) = input_test_writer();
        let input = native_input(&state, "device-a").unwrap();
        let gesture = input.gesture((640, 480)).unwrap();
        gesture.touch("down", (20, 30), 1).unwrap();
        gesture.touch("down", (40, 50), 2).unwrap();
        assert!(state.sessions.stop(Some("gesture")));
        let replacement = Arc::new(test_session("gesture", "11111111"));
        *replacement.video_size.lock().unwrap() = Some((640, 480));
        replacement.control.open().unwrap();
        state.sessions.0.lock().unwrap().current = Some(replacement.clone());
        assert_ne!(native_input(&state, "device-a").unwrap().token(), input.token());
        assert!(gesture.touch("move", (60, 50), 1).is_err());
        drop(gesture);
        let mut bytes = Vec::new();
        peer.read_to_end(&mut bytes).unwrap();
        writer.join().unwrap().unwrap();
        assert!(!old.control.is_open());
        assert_eq!(bytes.len(), 4 * 32);
        assert_eq!((bytes[1], bytes[33]), (ACTION_DOWN, ACTION_DOWN));
        let mut releases: Vec<_> = bytes[64..].chunks_exact(32).collect();
        releases.sort_by_key(|wire| wire[9]);
        assert_eq!(releases[0], &inject_touch(ACTION_UP, 1, 20, 30, 640, 480, 0, 0, 0));
        assert_eq!(releases[1], &inject_touch(ACTION_UP, 2, 40, 50, 640, 480, 0, 0, 0));
    }

    #[test]
    fn video_accept_returns_at_the_deadline_if_no_client_connects() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let cancel = AtomicBool::new(false);
        let timeout = Duration::from_millis(30);
        let started = Instant::now();
        assert!(accept_connection(&listener, &cancel, timeout, || Ok(()))
            .unwrap()
            .is_none());
        assert!(started.elapsed() >= timeout);
    }

    #[test]
    fn video_startup_header_tolerates_a_gap_longer_than_the_original_read_timeout() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut peer = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut stream, _) = listener.accept().unwrap();
        peer.write_all(b"sl").unwrap();
        let writer = thread::spawn(move || {
            thread::sleep(Duration::from_millis(650));
            peer.write_all(b"ate").unwrap();
        });
        let mut header = [0; 5];
        assert!(read_startup_header(
            &mut stream,
            &mut header,
            &AtomicBool::new(false),
            Duration::from_secs(3),
            || true,
        )
        .unwrap());
        assert_eq!(&header, b"slate");
        writer.join().unwrap();
    }

    #[test]
    fn video_startup_header_has_a_deadline_and_honors_cancellation() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut peer = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut stream, _) = listener.accept().unwrap();
        peer.write_all(b"x").unwrap();
        let mut header = [0; 5];
        let error = read_startup_header(
            &mut stream,
            &mut header,
            &AtomicBool::new(false),
            Duration::from_millis(30),
            || true,
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(!read_startup_header(
            &mut stream,
            &mut header,
            &AtomicBool::new(true),
            Duration::from_secs(2),
            || panic!("cancel must not probe the server"),
        )
        .unwrap());
    }

    #[test]
    fn key_tap_writes_down_then_up_and_clears_the_active_key() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let socket = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut peer, _) = listener.accept().unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        let mut control = SessionControl {
            stream: Some(socket),
            ..Default::default()
        };

        control.tap_key(4, 1).unwrap();

        let down = inject_keycode(ACTION_DOWN, 4, 0, 1);
        let up = inject_keycode(ACTION_UP, 4, 0, 1);
        let mut bytes = vec![0; down.len() + up.len()];
        peer.read_exact(&mut bytes).unwrap();
        assert_eq!(bytes, [down, up].concat());
        assert!(control.active_keys.is_empty());

        control.key(ACTION_DOWN, 4, 1).unwrap();
        control.stream = None;
        assert!(control.key(ACTION_UP, 4, 1).is_err());
        assert!(control.active_keys.contains(&4));
    }

    #[test]
    fn control_writer_releases_sent_keys_on_session_teardown() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let socket = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut peer, _) = listener.accept().unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        socket.set_write_timeout(Some(Duration::from_secs(2))).unwrap();
        let session = Arc::new(test_session("session", "11111111"));
        session.control.open().unwrap();
        let writer_session = session.clone();
        let writer = thread::spawn(move || writer_session.run_control_writer(socket, (640, 480)));
        session.post_control(None, |control| control.key(ACTION_DOWN, 4, 0)).unwrap();

        let mut received = [0; 14];
        peer.read_exact(&mut received).unwrap();
        assert_eq!(received, inject_keycode(ACTION_DOWN, 4, 0, 0));
        session.cancel.store(true, Ordering::Release);
        session.control.close();
        peer.read_exact(&mut received).unwrap();
        assert_eq!(received, inject_keycode(ACTION_UP, 4, 0, 0));
        writer.join().unwrap().unwrap();
        assert!(session.post_control(None, |_| Ok(())).is_err());
    }

    #[test]
    fn session_replacement_isolates_inputs_and_waits_for_old_cleanup() {
        use std::sync::mpsc::channel;

        let sessions = Arc::new(NativeSessions::default());
        let old = Arc::new(test_session("old", "11111111"));
        let new = Arc::new(test_session("new", "22222222"));
        let (old_started, started) = channel();
        let (allow_cleanup, cleanup) = channel();
        let (trace, events) = channel();
        let old_worker = old.clone();
        let old_trace = trace.clone();
        NativeSessions::start(&sessions, old.clone(), move || {
            old_worker.control.open().unwrap();
            *old_worker.video_size.lock().unwrap() = Some((640, 480));
            old_started.send(()).unwrap();
            cleanup.recv().unwrap();
            old_worker.control.close();
            old_trace
                .send("old restored power and released presenter")
                .unwrap();
        })
        .unwrap();
        started.recv_timeout(Duration::from_secs(5)).unwrap();

        // Stop must return without waiting on the deliberately blocked cleanup.
        assert!(sessions.stop(Some("old")));
        assert!(sessions.current().is_none());
        assert!(old.is_cancelled());
        assert!(old.with_control(|_| Ok(())).is_err());
        let new_worker = new.clone();
        NativeSessions::start(&sessions, new.clone(), move || {
            trace.send("new read power and acquired presenter").unwrap();
            assert_eq!(new_worker.video_size(), Some((1280, 720)));
            assert!(!new_worker.control.is_open());
            new_worker.control.open().unwrap();
            trace.send("new opened its own control queue").unwrap();
        })
        .unwrap();

        assert!(Arc::ptr_eq(&sessions.current().unwrap(), &new));
        assert!(!sessions.stop(Some("old")));
        assert!(new.video_size().is_none());
        *new.video_size.lock().unwrap() = Some((1280, 720));
        assert!(!new.control.is_open());
        assert!(events.try_recv().is_err());
        allow_cleanup.send(()).unwrap();
        for expected in [
            "old restored power and released presenter",
            "new read power and acquired presenter",
            "new opened its own control queue",
        ] {
            assert_eq!(
                events.recv_timeout(Duration::from_secs(5)).unwrap(),
                expected
            );
        }
    }

    #[test]
    fn session_stopped_before_its_turn_does_not_run() {
        use std::sync::mpsc::channel;
        let sessions = Arc::new(NativeSessions::default());
        let (unblock, cleanup) = channel();
        let (started, running) = channel();
        NativeSessions::start(
            &sessions,
            Arc::new(test_session("first", "11111111")),
            move || {
                started.send(()).unwrap();
                cleanup.recv().unwrap();
            },
        )
        .unwrap();
        running.recv_timeout(Duration::from_secs(5)).unwrap();

        let (trace, events) = channel();
        let middle_trace = trace.clone();
        NativeSessions::start(
            &sessions,
            Arc::new(test_session("middle", "22222222")),
            move || middle_trace.send("middle").unwrap(),
        )
        .unwrap();
        assert!(sessions.stop(Some("middle")));
        assert!(sessions.current().is_none());
        NativeSessions::start(
            &sessions,
            Arc::new(test_session("last", "33333333")),
            move || trace.send("last").unwrap(),
        )
        .unwrap();
        unblock.send(()).unwrap();
        assert_eq!(events.recv_timeout(Duration::from_secs(5)).unwrap(), "last");
    }

    #[test]
    fn session_event_identity_uses_opaque_request_id_and_actual_scid() {
        let id = NativeSessionId {
            request_id: "UI/opaque.01".into(),
            scid: "1234abcd".into(),
        };
        assert_eq!(
            serde_json::to_value(NativeVideoError {
                id: id.clone(),
                message: "disconnected",
            })
            .unwrap(),
            serde_json::json!({
                "requestId": "UI/opaque.01",
                "scid": "1234abcd",
                "message": "disconnected",
            })
        );
        assert_eq!(
            serde_json::to_value(NativeVideoFocus {
                id: id.clone(),
                occurred_at_ms: 1_700_000_000_000,
            })
            .unwrap(),
            serde_json::json!({
                "requestId": "UI/opaque.01",
                "scid": "1234abcd",
                "occurredAtMs": 1_700_000_000_000u64,
            })
        );
        assert_eq!(
            serde_json::to_value(NativeClipboard { id, text: "text" }).unwrap(),
            serde_json::json!({"requestId": "UI/opaque.01", "scid": "1234abcd", "text": "text"})
        );
    }

    #[test]
    fn gpu_fallback_waits_for_a_fresh_key_and_keeps_the_latest_header() {
        let mut recovery = GpuVideoRecovery::default();
        let now = Instant::now();
        recovery.remember_header(&[1, 2]);
        assert_eq!(recovery.accepts_packet(false, now), Ok(true));
        recovery.wait_for_key();
        assert_eq!(recovery.accepts_packet(false, now), Ok(false));
        recovery.remember_header(&[3, 4]);
        assert_eq!(recovery.accepts_packet(false, now), Ok(false));
        assert_eq!(recovery.accepts_packet(true, now), Ok(true));
        assert_eq!(recovery.header().unwrap(), &[3, 4]);
        assert_eq!(recovery.accepts_packet(false, now), Ok(true));
    }

    #[test]
    fn gpu_fallback_does_not_let_active_delta_input_freeze_forever() {
        let mut recovery = GpuVideoRecovery::default();
        recovery.wait_for_key();
        let now = Instant::now();
        let resume = now + Duration::from_secs(60);
        assert_eq!(recovery.accepts_packet(false, now), Ok(false));
        assert_eq!(recovery.accepts_packet(false, resume), Ok(false));
        for delta_ms in (300..12_000).step_by(300) {
            assert_eq!(
                recovery.accepts_packet(false, resume + Duration::from_millis(delta_ms)),
                Ok(false)
            );
        }
        assert!(recovery.accepts_packet(false, resume + Duration::from_secs(12)).is_err());
    }

    #[test]
    fn stats_use_the_frontend_json_field_names() {
        let stats = NativeVideoStats {
            id: NativeSessionId {
                request_id: "req".into(),
                scid: "01234567".into(),
            },
            width: 640,
            height: 480,
            packets: 10,
            config_packets: 1,
            key_frames: 1,
            bytes: 1024,
            emitted: 3,
            queue_full: 2,
            read_p95_ms: 1.0,
            emit_avg_ms: 2.0,
            render_frame_interval_p95_ms: 3.0,
            decoder_queue_delay_p95_ms: 4.0,
            ui_presenter_lock_wait_p95_ms: 5.0,
            read_per_sec: 6.0,
            host_queue_resyncs: 7,
            host_video_queue_p95_ms: 8.0,
            native_decode_work_p95_ms: 9.0,
            native_present_work_p95_ms: 10.0,
            decoder_path: Some(NATIVE_GPU_D3D11),
            control_queue_p95_ms: 11.0,
            control_job_p95_ms: 12.0,
        };
        let json = serde_json::to_value(stats).unwrap();
        assert_eq!(json["requestId"], "req");
        assert_eq!(json["scid"], "01234567");
        assert_eq!(json["queueFull"], 2);
        assert_eq!(json["hostQueueResyncs"], 7);
        assert_eq!(json["decoderPath"], "gpu-d3d11");
        for (name, expected) in [
            ("readP95Ms", 1.0),
            ("emitAvgMs", 2.0),
            ("renderFrameIntervalP95Ms", 3.0),
            ("decoderQueueDelayP95Ms", 4.0),
            ("uiPresenterLockWaitP95Ms", 5.0),
            ("readPerSec", 6.0),
            ("hostVideoQueueP95Ms", 8.0),
            ("nativeDecodeWorkP95Ms", 9.0),
            ("nativePresentWorkP95Ms", 10.0),
            ("controlQueueP95Ms", 11.0),
            ("controlJobP95Ms", 12.0),
        ] {
            assert_eq!(json[name], expected);
        }
        assert!(json.get("dropped").is_none());
        assert!(json.get("emitP95Ms").is_none());
    }

    #[test]
    fn new_session_metadata_requires_a_new_request_even_at_same_dimensions() {
        let mut header = [0u8; PACKET_HEADER_SIZE];
        header[0] = 0x80;
        header[4..8].copy_from_slice(&1280u32.to_be_bytes());
        header[8..12].copy_from_slice(&720u32.to_be_bytes());
        assert!(encoder_boundary_error(&header, (1280, 720)).contains("重新配置"));
        assert!(encoder_boundary_error(&header, (720, 1280)).contains("尺寸已改变"));
        header[0] = 0;
        assert!(encoder_boundary_error(&header, (1280, 720)).contains("invalid"));
    }

    #[test]
    fn timing_window_keeps_recent_bounded_samples_and_resets() {
        let samples = RecentMillis::default();
        for _ in 0..256 {
            samples.record(Duration::from_secs(1));
        }
        for _ in 0..256 {
            samples.record(Duration::from_millis(10));
        }
        assert_eq!(samples.take_p95(), 10.0);
        assert_eq!(samples.take_p95(), 0.0);
    }

    #[test]
    fn adb_deadline_does_not_wait_for_a_hung_owned_child() {
        let started = Instant::now();
        let error = run_owned_command(
            ProcessCommand::new("powershell.exe")
                .creation_flags(0x0800_0000)
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    "Start-Sleep -Seconds 30",
                ]),
            Duration::from_millis(200),
        )
        .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn owned_command_captures_output_and_exit_status_without_adb() {
        let output = run_owned_command(
            ProcessCommand::new("cmd.exe")
                .creation_flags(0x0800_0000)
                .args(["/d", "/c", "echo out & echo err 1>&2 & exit /b 3"]),
            Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(output.status.code(), Some(3));
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "out");
        assert_eq!(String::from_utf8_lossy(&output.stderr).trim(), "err");
    }

    #[test]
    fn video_surface_ex_style_avoids_topmost_which_breaks_dxgi_swap_chain() {
        let style = video_surface_ex_style();
        assert_eq!(style & WS_EX_TOPMOST, 0);
        // 覆盖层自己收鼠标注入触摸（跨进程穿透对 WebView2 无效），不能带
        // WS_EX_TRANSPARENT。
        assert_eq!(style & WS_EX_TRANSPARENT, 0);
        assert_ne!(style & WS_EX_NOACTIVATE, 0);
        // Keep the video HWND eligible for tools that skip tool windows.
        assert_eq!(style & WS_EX_TOOLWINDOW, 0);
    }

    /// End-to-end check of the real surface path: build a parent window, create
    /// the child video surface under it and initialize the D3D11 presenter.
    /// This is the exact code path the app uses, so a swap-chain rejection shows
    /// up here instead of only on a physical device.
    #[test]
    fn create_surface_under_initializes_presenter_for_real_hwnd() {
        use device_console_host_windows::presenter::Nv12Frame;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindow, IsWindowVisible,
            RegisterClassW, ShowWindow, CS_HREDRAW, CS_VREDRAW, GW_OWNER, SW_SHOW, WNDCLASSW,
            WS_OVERLAPPEDWINDOW,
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

        let outcome = create_surface_under(
            parent,
            12,
            30,
            195,
            439,
            Arc::new(Mutex::new(None)),
            Arc::new(NativeSessions::default()),
        );
        let result = match outcome {
            Ok((hwnd, mut presenter)) => {
                let surface = hwnd_from_isize(hwnd);
                let mut origin = POINT { x: 12, y: 30 };
                let mut rect: RECT = unsafe { std::mem::zeroed() };
                let bounds_match = unsafe {
                    GetWindow(surface, GW_OWNER) == parent
                        && ClientToScreen(parent, &mut origin) != 0
                        && GetWindowRect(surface, &mut rect) != 0
                        && (rect.left, rect.top, rect.right, rect.bottom)
                            == (origin.x, origin.y, origin.x + 195, origin.y + 439)
                };
                let starts_visible = unsafe { IsWindowVisible(surface) != 0 };
                let cover = set_video_popup_covered(true);
                let hidden = unsafe { IsWindowVisible(surface) == 0 };
                // Moving or resizing the app must not pop video back over the dialog.
                update_tracker_rect(18, 34, 195, 439);
                if let Some(tracker) = TRACKER.lock().unwrap().as_ref() {
                    tracker.reposition();
                }
                let stays_hidden = unsafe { IsWindowVisible(surface) == 0 };
                let uncover = set_video_popup_covered(false);
                let visible_again = unsafe { IsWindowVisible(surface) != 0 };
                let pixels = [81, 81, 81, 81, 90, 240];
                let presented = presenter.present_nv12(Nv12Frame {
                    data: &pixels,
                    width: 2,
                    height: 2,
                    stride: 2,
                    plane_height: 2,
                    color: Default::default(),
                });
                uninstall_parent_tracker();
                unsafe {
                    DestroyWindow(surface);
                }
                if !bounds_match {
                    Err("video window bounds did not match the separate video rectangle".into())
                } else if !(starts_visible && hidden && stays_hidden && visible_again) {
                    Err("video popup did not stay hidden until the tool dialog closed".into())
                } else {
                    cover.and(uncover).and(presented)
                }
            }
            Err(error) => Err(error),
        };
        unsafe {
            DestroyWindow(parent);
        }
        result.expect("create_surface_under should initialize the D3D11 presenter");
    }

    #[test]
    fn releasing_local_inputs_twice_does_not_send_duplicate_ups() {
        let (state, session, mut peer, writer) = input_test_writer();
        send_native_touch(&state, "down", (20, 30), 1, Some("gesture"), true).unwrap();
        session.with_control(|control| control.release_inputs(true)).unwrap();
        session.with_control(|control| control.release_inputs(true)).unwrap();
        session.control.close();
        writer.join().unwrap().unwrap();
        let mut bytes = Vec::new();
        peer.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes.len(), 64);
        assert_eq!(bytes[32..], inject_touch(ACTION_UP, 1, 20, 30, 640, 480, 0, 0, 0));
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
        assert_eq!(
            renderer_mode_from_env(Some("composition".to_string())),
            RendererMode::NativeComposition
        );
    }

    #[test]
    fn native_pipeline_covers_popup_and_composition() {
        assert!(uses_native_pipeline(RendererMode::NativePrimary));
        assert!(uses_native_pipeline(RendererMode::NativeComposition));
        assert!(!uses_native_pipeline(RendererMode::WebCodecsFallback));
    }

    #[test]
    fn composition_surface_rejects_mismatched_or_missing_tree() {
        // 无树 → "合成树未建立"；有树 → parent=0 必与已绑主窗不匹配
        // （建树拒绝空 HWND）。两种顺序下结果都必须是 Err——这是回退链
        // 第一级（合成失败回落 popup）的触发条件。
        assert!(create_composition_surface(0, 0, 0, 64, 64).is_err());
    }

    /// 端到端：真实 HWND 上建树 + 合成交换链 attach/set_rect/present/detach。
    /// 覆盖 Task 10「交换链可来自任意 device」与 Task 11 的挂接路径；
    /// 无 GPU 环境跳过。
    #[test]
    fn composition_surface_presents_frame_on_real_hwnd() {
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

        let class_name = wide("DeviceConsoleCompositionTestParent");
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
                320,
                240,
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

        let result = (|| -> Result<(), String> {
            // composition-shared 全局树只绑第一个窗口：本测试是进程内唯一建树者。
            composition_shared::enable();
            let context = composition_shared::get_or_init(parent as isize)?
                .ok_or_else(|| "enable 后未建树".to_string())?;
            let mut presenter = create_composition_surface(parent as isize, 8, 8, 64, 64)?;
            // 2x2 NV12：Y 4 字节 + UV 2 字节，走完渲染管线即可。
            let data = [0x10u8, 0x10, 0x10, 0x10, 0x80, 0x80];
            let frame = device_console_host_windows::presenter::Nv12Frame {
                width: 2,
                height: 2,
                stride: 2,
                plane_height: 2,
                data: &data,
                color: Default::default(),
            };
            presenter.present_nv12(frame)?;
            context.commit()?;
            presenter.detach()?;
            context.commit()?;
            Ok(())
        })();

        unsafe {
            DestroyWindow(parent);
        }
        result.expect("composition surface should attach, present and detach on a real hwnd");
    }

    #[test]
    fn composition_only_with_explicit_value() {
        assert!(composition_requested(Some("composition")));
        assert!(!composition_requested(None));
        assert!(!composition_requested(Some("native")));
        assert!(!composition_requested(Some("webcodecs")));
    }

    #[test]
    fn state_presenter_slot_holds_trait_object() {
        use device_console_host_windows::presenter::VideoPresenter;
        let state = NativeSurfaceState::default();
        let guard = state.presenter.lock().unwrap();
        let slot: &Option<Box<dyn VideoPresenter>> = &*guard;
        assert!(slot.is_none());
    }
}
