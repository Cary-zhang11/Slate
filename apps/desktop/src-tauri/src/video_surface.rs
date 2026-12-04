use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use std::collections::HashSet;
use std::ffi::c_void;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command as ProcessCommand, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, TrySendError};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use device_console_host_windows::d3d11_presenter::D3d11Presenter;
use device_console_host_windows::h264_decoder::{DecodedFrame, H264Decoder};
use device_console_host_windows::presenter::{PresenterKind, VideoPresenter};
use device_console_host_windows::scrcpy_control::{
    collapse_panels, expand_notification_panel, expand_settings_panel, get_clipboard,
    inject_keycode, inject_scroll, inject_text, inject_touch, rotate_device, set_clipboard,
    set_screen_power_mode, ACTION_DOWN, ACTION_MOVE, ACTION_UP, BUTTON_NONE, BUTTON_PRIMARY,
    COPY_KEY_COPY,
};
use device_console_host_windows::scrcpy_protocol::{
    VideoCodec, VideoPacketHeader, PACKET_HEADER_SIZE,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};
use windows_sys::Win32::Foundation::{
    GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetCursorPos, GetWindowRect,
    LoadCursorW,
    RegisterClassW, SetCursor, SetWindowPos, ShowWindow, IDC_ARROW, SWP_NOACTIVATE, SWP_NOZORDER,
    SWP_SHOWWINDOW, SW_SHOW, WNDCLASSW, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN,
    WM_MOUSEMOVE, WM_MOVE, WM_RBUTTONDOWN, WM_SETCURSOR, WM_SHOWWINDOW, WM_SIZE, WM_SIZING,
    WM_WINDOWPOSCHANGED, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_NOACTIVATE, WS_POPUP, WS_VISIBLE,
};

const CLASS_NAME: &str = "DeviceConsoleVideoSurface";
const ERROR_CLASS_ALREADY_EXISTS: u32 = 1410;
const SURFACE_SUBCLASS_ID: usize = 0x534C4154; // "SLAT"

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
    stream: Arc<Mutex<Option<NativeStreamHandle>>>,
    control: Arc<Mutex<Option<TcpStream>>>,
    video_size: Arc<Mutex<Option<(u32, u32)>>>,
    active_touches: Arc<Mutex<HashSet<i64>>>,
    active_keys: Arc<Mutex<HashSet<i32>>>,
    renderer_mode: Arc<Mutex<RendererMode>>,
    fallback_reason: Arc<Mutex<Option<String>>>,
    presenter: Arc<Mutex<Option<Box<dyn VideoPresenter>>>>,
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
    /// 相邻两包"读完 payload"的间隔 p95（毫秒）。反映 socket/编码器侧的出帧抖动，
    /// 是我们这一侧管线之前的第一段。
    pub read_p95_ms: f64,
    /// 每包 `app.emit` 调用耗时 p95（毫秒）。反映 JSON + base64 序列化与投递开销，
    /// 是 Rust→JS 这一段。
    pub emit_p95_ms: f64,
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

/// 覆盖层自处理鼠标输入所需的共享句柄。
///
/// 为什么不能靠穿透把鼠标交给下方 canvas：WM_NCHITTEST 返回 HTTRANSPARENT
/// 的穿透只对**同线程**窗口生效，而 WebView2 的内容窗口属于浏览器子进程
/// （msedgewebview2.exe），跨进程穿透不成立——点击会被覆盖层吞掉，表现为
/// "原生模式下完全无法操作手机"。因此覆盖层自己收鼠标事件，直接换算成
/// 视频坐标注入设备触摸；键盘仍留在 WebView2（WS_EX_NOACTIVATE 不抢焦点）。
struct SurfaceInput {
    control: Arc<Mutex<Option<TcpStream>>>,
    video_size: Arc<Mutex<Option<(u32, u32)>>>,
    left_down: bool,
}

static SURFACE_INPUT: Mutex<Option<SurfaceInput>> = Mutex::new(None);

/// Android KEYCODE_BACK / KEYCODE_HOME：覆盖层右键=返回、中键=主页（scrcpy 约定）。
const SURFACE_KEYCODE_BACK: i32 = 4;
const SURFACE_KEYCODE_HOME: i32 = 3;
/// 覆盖层鼠标用的固定指针 ID。
const SURFACE_POINTER_ID: i64 = 1;

unsafe extern "system" fn surface_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEMOVE | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
            surface_mouse(hwnd, message, lparam);
            0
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
    // GET_X_LPARAM/GET_Y_LPARAM：低/高 16 位按有符号取（多显示器负坐标安全）。
    let x = (lparam & 0xffff) as i16 as i32;
    let y = ((lparam >> 16) & 0xffff) as i16 as i32;
    let mut guard = match SURFACE_INPUT.lock() {
        Ok(guard) => guard,
        Err(_) => return,
    };
    let Some(input) = guard.as_mut() else {
        return;
    };
    match message {
        WM_LBUTTONDOWN => {
            input.left_down = true;
            surface_send_touch(input, hwnd, ACTION_DOWN, x, y);
        }
        WM_MOUSEMOVE => {
            if input.left_down {
                surface_send_touch(input, hwnd, ACTION_MOVE, x, y);
            }
        }
        WM_LBUTTONUP => {
            if input.left_down {
                input.left_down = false;
                surface_send_touch(input, hwnd, ACTION_UP, x, y);
            }
        }
        WM_RBUTTONDOWN => surface_send_key(input, SURFACE_KEYCODE_BACK),
        WM_MBUTTONDOWN => surface_send_key(input, SURFACE_KEYCODE_HOME),
        _ => {}
    }
}

/// 把覆盖层客户区坐标换算成视频像素坐标并注入触摸。up 前丢帧等情况由
/// device_console_native_touch 同款的"DOWN 前补发残留 UP"在 JS 路径兜底；
/// 覆盖层路径按下必经过本函数的 DOWN，UP 丢失只影响下一次按下前的窗口期，
/// 同样由服务端的 pointer 清理逻辑兜底。
fn surface_send_touch(input: &SurfaceInput, hwnd: HWND, action: u8, x: i32, y: i32) {
    let Some((video_w, video_h)) = input.video_size.lock().ok().and_then(|guard| *guard) else {
        return;
    };
    let mut rect: RECT = unsafe { std::mem::zeroed() };
    unsafe {
        GetClientRect(hwnd, &mut rect);
    }
    let popup_w = (rect.right - rect.left).max(1);
    let popup_h = (rect.bottom - rect.top).max(1);
    let vx = x.clamp(0, popup_w - 1) * video_w as i32 / popup_w;
    let vy = y.clamp(0, popup_h - 1) * video_h as i32 / popup_h;
    let active = action != ACTION_UP;
    let message = inject_touch(
        action,
        SURFACE_POINTER_ID,
        vx,
        vy,
        video_w as u16,
        video_h as u16,
        if active { 0xffff } else { 0 },
        if action == ACTION_DOWN {
            BUTTON_PRIMARY
        } else {
            0
        },
        if active { BUTTON_PRIMARY } else { 0 },
    );
    let _ = send_control_bytes(&input.control, &message);
}

fn surface_send_key(input: &SurfaceInput, keycode: i32) {
    let down = inject_keycode(ACTION_DOWN, keycode, 0, 0);
    if send_control_bytes(&input.control, &down).is_err() {
        return;
    }
    let up = inject_keycode(ACTION_UP, keycode, 0, 0);
    let _ = send_control_bytes(&input.control, &up);
}

/// 覆盖层创建/复用成功后挂上输入句柄（控制通道与视频尺寸的共享引用）。
fn arm_surface_input(state: &NativeSurfaceState) {
    if let Ok(mut input) = SURFACE_INPUT.lock() {
        *input = Some(SurfaceInput {
            control: state.control.clone(),
            video_size: state.video_size.clone(),
            left_down: false,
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

static COMPACT_LAYOUT: Mutex<Option<CompactLayout>> = Mutex::new(None);

/// 最近一次投屏的视频尺寸（任何渲染路径都更新）。WM_SIZING 等比锁定的兜底
/// 数据源：popup 路径优先用 TRACKER.video_size，合成/WebCodecs 路径没有
/// tracker，用本静态量保证拖动窗口时等比锁定同样生效。
static LAST_VIDEO_SIZE: Mutex<Option<(u32, u32)>> = Mutex::new(None);

/// 覆盖层与主窗的跟随关系。`x/y/width/height` 始终存主窗客户区坐标，
/// 显示时经 `ClientToScreen` 换算成屏幕坐标（顶层窗口用屏幕坐标定位）。
/// HWND 存 isize：裸指针非 Sync，无法放进 static Mutex。
struct SurfaceTracker {
    parent: isize,
    popup: isize,
    client_x: i32,
    client_y: i32,
    width: u32,
    height: u32,
    /// 与 NativeSurfaceState 共享：WM_SIZE 重算矩形后同步 ResizeBuffers。
    presenter: Arc<Mutex<Option<Box<dyn VideoPresenter>>>>,
    /// 与 NativeSurfaceState 共享：精简几何按视频真实宽高比做 letterbox 适配。
    video_size: Arc<Mutex<Option<(u32, u32)>>>,
}

impl SurfaceTracker {
    fn reposition(&self) {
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
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW,
            );
        }
    }

    /// 精简模式：按主窗客户区 + 视频宽高比重算矩形（与前端 CSS 等比适配同式：
    /// 宽取 min(舞台宽, 舞台高×ar)，高由宽推出，居中）。返回矩形是否变化。
    fn refit_compact(&mut self, layout: CompactLayout) -> bool {
        let Some((video_w, video_h)) = self.video_size.lock().ok().and_then(|guard| *guard)
        else {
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

/// 精简几何开启且当前是 popup 覆盖层时，按主窗尺寸重算并同步位置与缓冲。
/// 矩形未变时不动（去重，避免 WM_SIZE 风暴期多余 ResizeBuffers）。
fn apply_compact_layout() {
    let layout = match COMPACT_LAYOUT.lock() {
        Ok(guard) => *guard,
        Err(_) => None,
    };
    let Some(layout) = layout else {
        return;
    };
    if let Ok(mut guard) = TRACKER.lock() {
        if let Some(tracker) = guard.as_mut() {
            if !tracker.refit_compact(layout) {
                return;
            }
            tracker.reposition();
            if let Ok(mut slot) = tracker.presenter.lock() {
                if let Some(presenter) = slot.as_mut() {
                    if let Err(error) = presenter.resize(tracker.width, tracker.height) {
                        diag_log(&format!("compact refit resize failed: {error}"));
                    }
                }
            }
        }
    }
}

/// 精简模式拖动窗口边缘时，在 WM_SIZING 内同步改写建议矩形，强制窗口保持视频
/// 宽高比（舞台区宽/高 = 视频宽/高）：拖动任意边/角，窗口整体等比变化，画面
/// 始终填满舞台，任何拖动态都没有 letterbox 黑边。仅 compact 几何开启且视频
/// 尺寸已知（popup 覆盖层存在）时生效；返回 false 表示不干预默认拖拽。
fn enforce_compact_aspect(hwnd: HWND, edge: usize, rect: *mut RECT) -> bool {
    if rect.is_null() {
        return false;
    }
    let layout = match COMPACT_LAYOUT.lock() {
        Ok(guard) => *guard,
        Err(_) => None,
    };
    let Some(layout) = layout else {
        return false;
    };
    // popup 路径优先取 tracker 共享的视频尺寸；合成/WebCodecs 路径没有 tracker，
    // 回退到全局最近视频尺寸，保证等比锁定在任意渲染路径下都生效。
    let video = match TRACKER.lock() {
        Ok(guard) => guard
            .as_ref()
            .filter(|tracker| tracker.parent == hwnd as isize)
            .and_then(|tracker| {
                tracker
                    .video_size
                    .lock()
                    .ok()
                    .and_then(|size| *size)
            }),
        Err(_) => None,
    }
    .or_else(|| LAST_VIDEO_SIZE.lock().ok().and_then(|size| *size));
    let Some((video_w, video_h)) = video else {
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
    presenter: Arc<Mutex<Option<Box<dyn VideoPresenter>>>>,
    video_size: Arc<Mutex<Option<(u32, u32)>>>,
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
            video_size,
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
    adb_process()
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
    // 主线程立即断开 control / video_size，避免与异步回收的旧会话竞态覆盖新会话。
    if let Ok(mut guard) = state.control.lock() {
        *guard = None;
    }
    if let Ok(mut guard) = state.video_size.lock() {
        *guard = None;
    }
    if let Ok(mut guard) = LAST_VIDEO_SIZE.lock() {
        *guard = None;
    }
    handle.cancel.store(true, Ordering::Relaxed);
    // 异步回收：旧线程 cleanup（kill server、adb reverse --remove）可能耗时 1-3 秒，
    // 放后台 join，避免阻塞主线程导致点击投屏时 UI 无响应。
    if let Some(join) = handle.join.take() {
        thread::spawn(move || {
            let _ = join.join();
        });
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

fn send_control_bytes(control: &Arc<Mutex<Option<TcpStream>>>, bytes: &[u8]) -> Result<(), String> {
    let mut guard = control
        .lock()
        .map_err(|_| "control socket state lock failed".to_string())?;
    let stream = guard
        .as_mut()
        .ok_or_else(|| "scrcpy control socket is not connected".to_string())?;
    let kind = bytes.first().copied().unwrap_or(0xff);
    let result = stream.write_all(bytes);
    let outcome = match &result {
        Ok(()) => "ok".to_string(),
        Err(error) => format!("ERR {error}"),
    };
    // 每条控制消息（触摸 move 每秒数百次）同步写文件+终端会随操作累积拖慢
    // 输入路径；默认关闭，只有显式开启 SLATE_DIAG_CTRL 才记录。
    if std::env::var_os("SLATE_DIAG_CTRL").is_some() {
        diag_log(&format!(
            "CTRL TX type={kind} len={} {outcome}",
            bytes.len()
        ));
    }
    let _ = kind;
    result.map_err(|error| format!("write control message failed: {error}"))
}

/// 发送一条控制消息，写失败时把通道标记为失效（置空），避免后续每次操作
/// 都对着一条已死的 socket 空写、界面只看到笼统失败。
fn send_control_or_reset(
    control: &Arc<Mutex<Option<TcpStream>>>,
    bytes: &[u8],
) -> Result<(), String> {
    match send_control_bytes(control, bytes) {
        Ok(()) => Ok(()),
        Err(error) => {
            if let Ok(mut guard) = control.lock() {
                *guard = None;
            }
            Err(error)
        }
    }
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
    presenter: Arc<Mutex<Option<Box<dyn VideoPresenter>>>>,
    listener: TcpListener,
    cancel: Arc<AtomicBool>,
) -> Result<(), String> {
    diag_log(&format!(
        "=== NEW STREAM scid={scid} port={port} serial={serial} ==="
    ));
    let socket_name = format!("scrcpy_{scid}");
    // jar 路径固定（不带 scid），配合存在性检查实现跨会话缓存，避免每次启动重复 push。
    let remote_jar = "/data/local/tmp/scrcpy-server-v5.0.1.jar".to_string();
    // 画质/性能参数（可用环境变量覆盖，便于 A/B 实测）：
    //   SLATE_MAX_SIZE  长边像素，默认 1280
    //   SLATE_BIT_RATE  码率，默认 16000000
    //   SLATE_MAX_FPS   帧率上限，默认 90
    //
    // 为什么默认 1280 而不是 0（原始 1080x2340）：
    //   1) 帧率：设备编译器 c2.qti.avc.encoder 在 1080x2340 下跑不满 60fps，
    //      实测只有 17fps 左右（诊断浮层"包/发"计数增长慢，瓶颈在设备侧，
    //      不是我们的 IPC 或 canvas）。降分辨率直接减轻编码器负载。
    //   2) 清晰度：canvas 实际显示宽度仅约 330 CSS px，1080 源被缩小约 3.3 倍，
    //      浏览器合成器对 canvas 纹理只做线性过滤（无 mipmap），大倍率缩小时
    //      高频细节直接混叠成模糊。590x1280（长边 1280）只需缩小约 1.8 倍，
    //      且码率相对充裕、压缩伪影更少，视觉上反而更锐利。
    //   3) 码率提到 12M：分辨率降了，每像素比特更充裕，静态文字边缘更干净。
    // clipboard_autosync=true：让 server 回报设备剪贴板变化并对 SET_CLIPBOARD
    // 回 ACK_CLIPBOARD（中文输入依赖此路径）。
    // cleanup=false：退出时不改动设备端残留状态，避免影响后续会话。
    let max_size = std::env::var("SLATE_MAX_SIZE").unwrap_or_else(|_| "1280".to_string());
    let bit_rate = std::env::var("SLATE_BIT_RATE").unwrap_or_else(|_| "16000000".to_string());
    let max_fps = std::env::var("SLATE_MAX_FPS").unwrap_or_else(|_| "90".to_string());
    let server_options = format!(
        "CLASSPATH={remote_jar} app_process / com.genymobile.scrcpy.Server 5.0.1 scid={scid} log_level=debug video=true video_bit_rate={bit_rate} max_size={max_size} max_fps={max_fps} stay_awake=true audio=false control=true cleanup=false clipboard_autosync=true send_device_meta=true send_frame_meta=true send_stream_meta=true"
    );
    diag_log(&format!("SERVER CMD {server_options}"));

    let _ = run_adb(&[
        "-s",
        &serial,
        "reverse",
        "--remove",
        &format!("localabstract:{socket_name}"),
    ]);
    // 仅当设备上不存在该 jar 时才 push（缓存命中可省去数百 ms 传输）。
    let exists = run_adb(&["-s", &serial, "shell", "[", "-f", &remote_jar, "]", "&&", "echo", "ok"]);
    let need_push = match &exists {
        Ok(output) => !String::from_utf8_lossy(&output.stdout).contains("ok"),
        Err(_) => true,
    };
    if need_push {
        let push = run_adb(&["-s", &serial, "push", &server_path, &remote_jar])?;
        require_adb_success("adb push", &push)?;
    }
    let reverse = run_adb(&[
        "-s",
        &serial,
        "reverse",
        &format!("localabstract:{socket_name}"),
        &format!("tcp:{port}"),
    ])?;
    require_adb_success("adb reverse", &reverse)?;

    // 只清理"我们自己 scid"的残留 server，绝不能全局 pkill：
    // 全局 pkill 会杀掉 Cove/QtScrcpy 等其它投屏工具的 server，触发它们
    // 自动重启并反过来抢占同一个显示编码器，把我们的 server 挤掉 ——
    // 表现就是"不操作也在几秒内断开，server 日志只有 Terminated 无错误"。
    let _ = run_adb(&[
        "-s",
        &serial,
        "shell",
        &format!("pkill -f 'scid={scid}'; true"),
    ]);
    thread::sleep(Duration::from_millis(200));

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
    let mut server = adb_process()
        .args(["-s", &serial, "shell", &server_options])
        .stdin(Stdio::null())
        .stdout(log_out)
        .stderr(log_err)
        .spawn()
        .map_err(|error| format!("failed to start scrcpy server: {error}"))?;
    diag_log(&format!("SERVER spawned pid={}", server.id()));

    let emitted = Arc::new(AtomicU64::new(0));
    let emitted_bytes = Arc::new(AtomicU64::new(0));
    // emit 耗时统计（毫秒累计 + 样本数），由 worker 线程写入、收包循环读取，
    // 用于区分"Rust 投递慢"和"socket 出帧慢"两种抖动来源。
    let emit_cost_ms_x1000 = Arc::new(AtomicU64::new(0));
    let emit_cost_samples = Arc::new(AtomicU64::new(0));
    // 队列过小会在 JS 主线程瞬时卡顿（base64 解码大关键帧）时丢 delta 帧，
    // 破坏 H.264 参考链导致花屏直到下一关键帧；加大到 128 帧缓冲避免丢帧。
    let (packet_tx, packet_rx) = sync_channel::<PacketMessage>(128);
    let worker_app = app.clone();
    let worker_emitted = emitted.clone();
    let worker_bytes = emitted_bytes.clone();
    let worker_emit_cost = emit_cost_ms_x1000.clone();
    let worker_emit_samples = emit_cost_samples.clone();
    let worker_mode = renderer_mode;
    let mut emit_thread = Some(thread::spawn(move || {
        while let Ok(message) = packet_rx.recv() {
            if matches!(worker_mode, RendererMode::WebCodecsFallback) {
                let bytes = message.data.len() as u64;
                let started = Instant::now();
                let _ = worker_app.emit(
                    "native-scrcpy-packet",
                    NativeH264Packet {
                        config: message.config,
                        key: message.key,
                        pts: message.pts,
                        data: BASE64.encode(&message.data),
                    },
                );
                let cost = started.elapsed().as_secs_f64() * 1_000_000.0;
                worker_emit_cost.fetch_add(cost as u64, Ordering::Relaxed);
                worker_emit_samples.fetch_add(1, Ordering::Relaxed);
                worker_emitted.fetch_add(1, Ordering::Relaxed);
                worker_bytes.fetch_add(bytes, Ordering::Relaxed);
            }
        }
    }));
    let packet_tx = Arc::new(Mutex::new(Some(packet_tx)));
    let cleanup_tx = packet_tx.clone();
    let cleanup_control = control.clone();
    let cleanup_touches = active_touches.clone();
    let cleanup_keys = active_keys.clone();
    // 与 Cove 一致：投屏期间让设备保持唤醒，退出后恢复原设置。
    // scrcpy 的 stay_awake 只防止 system suspend，屏幕仍会熄屏；熄屏后
    // SurfaceControl 编码器可能停摆并让 server 退出（日志：无错误、5s 后断）。
    let stay_on_before = run_adb(&[
        "-s",
        &serial,
        "shell",
        "settings get global stay_on_while_plugged_in",
    ])
    .ok()
    .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
    .filter(|value| !value.is_empty() && value.chars().all(|c| c.is_ascii_digit()));
    let _ = run_adb(&["-s", &serial, "shell", "svc power stayon true"]);
    diag_log(&format!(
        "POWER stayon=true previous={:?}",
        stay_on_before.as_deref().unwrap_or("unknown")
    ));
    let cleanup_stay_on = stay_on_before.clone();

    let mut cleanup = |server: &mut Child| {
        // 关键诊断：进入清理时 server 若已退出（Some），说明是它自己死的；
        // 若仍在运行（None），说明是清理流程主动杀的。
        diag_log(&format!("CLEANUP enter server_status={:?}", server.try_wait()));
        if let Some(value) = &cleanup_stay_on {
            let _ = run_adb(&[
                "-s",
                &serial,
                "shell",
                &format!("settings put global stay_on_while_plugged_in {value}"),
            ]);
        }
        release_control_inputs(&cleanup_control, &cleanup_touches, &cleanup_keys);
        // control / video_size 的清理由 stop_stream 主线程完成，避免异步回收覆盖新会话。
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
        // 保留 jar 缓存，不再删除，下次启动可命中缓存跳过 push。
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
    // scrcpy only pushes frames when the device screen changes; a static
    // screen produces no packets for arbitrarily long periods. A long read
    // timeout would tear down a healthy stream, so poll with a short timeout
    // and treat idleness as "no new frame yet".
    stream
        .set_read_timeout(Some(Duration::from_millis(500)))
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
    // accept() 得到的 socket 在 Windows 下会继承监听套接字的非阻塞状态，
    // 必须显式转回阻塞：否则下面的读取线程会立刻拿到 WouldBlock，
    // 被误判成"控制通道已断开"，表现为一点投屏就自动关闭。
    if let Err(error) = control_stream.set_nonblocking(false) {
        cleanup(&mut server);
        return Err(format!("set control blocking failed: {error}"));
    }
    let _ = control_stream.set_nodelay(true);
    // 持续读取设备->主机消息（剪贴板等）：控制通道真正断开时立即上报，
    // 避免"视频还在但触摸全部失效"的半死状态。
    if let Ok(mut reader) = control_stream.try_clone() {
        let reader_app = app.clone();
        let reader_cancel = cancel.clone();
        let reader_serial = serial.clone();
        thread::spawn(move || {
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
                match read {
                    Ok(0) => {
                        // EOF 是关键分界：若此时 server 进程仍在，说明是 server 主动
                        // 关闭控制 socket（多半是收到了它认为非法的控制消息）；
                        // 若进程已不在，则是 server 崩溃/退出连带断开。
                        let processes = adb_process()
                            .args([
                                "-s",
                                &reader_serial,
                                "shell",
                                "pgrep -af com.genymobile.scrcpy.Server",
                            ])
                            .output()
                            .map(|output| {
                                String::from_utf8_lossy(&output.stdout)
                                    .lines()
                                    .filter(|line| !line.contains("pgrep"))
                                    .collect::<Vec<_>>()
                                    .join(" | ")
                            })
                            .unwrap_or_else(|error| format!("adb failed: {error}"));
                        diag_log(&format!(
                            "CTRL EOF after {}ms total_rx={} cancel={} server_alive=[{processes}]",
                            started.elapsed().as_millis(),
                            total_rx,
                            reader_cancel.load(Ordering::Relaxed)
                        ));
                        if !reader_cancel.load(Ordering::Relaxed) {
                            let _ = reader_app
                                .emit("native-video-error", "控制通道已断开".to_string());
                        }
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
                                        pending[1],
                                        pending[2],
                                        pending[3],
                                        pending[4],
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
                                            let _ = reader_app.emit("device-clipboard-changed", text.to_string());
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
                        diag_log(&format!(
                            "CTRL read ERROR error={error} kind={:?} cancel={}",
                            error.kind(),
                            reader_cancel.load(Ordering::Relaxed)
                        ));
                        if !reader_cancel.load(Ordering::Relaxed) {
                            let _ = reader_app
                                .emit("native-video-error", "控制通道读取失败".to_string());
                        }
                        break;
                    }
                }
            }
        });
    }
    if let Ok(mut guard) = control.lock() {
        *guard = Some(control_stream);
    }
    if let Ok(mut guard) = video_size.lock() {
        *guard = Some((width, height));
    }
    if let Ok(mut guard) = LAST_VIDEO_SIZE.lock() {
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
    // 统计样本（仅用于诊断，不影响数据流）：读包间隔，每 2 秒窗口重置。
    let mut read_intervals_ms: Vec<f64> = Vec::new();
    let mut last_read_at: Option<Instant> = None;
    let mut window_reads: u64 = 0;
    // 原生渲染管线：解码与呈递移出 socket 读循环。读循环只把包推进有界
    // 队列；解码线程解每一包（保住 H.264 参考链），呈递线程只画最新帧。
    // 否则 Present 的 vsync 阻塞 + CPU NV12→BGRA 转换会拖住 socket 读取，
    // 形成 TCP 背压，延迟单调增长（可感的"越用越卡"），每帧纹理分配抖动
    // 还会顶死 server。
    let decoded_frames = Arc::new(AtomicU64::new(0));
    let presented_frames = Arc::new(AtomicU64::new(0));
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
    }
    impl Drop for PipelineGuard {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            self.latest.1.notify_all();
        }
    }
    let _pipeline_guard = PipelineGuard {
        stop: pipeline_stop.clone(),
        latest: latest_frame.clone(),
    };
    let (decode_tx, decode_rx) = sync_channel::<PacketMessage>(64);
    if uses_native_pipeline(renderer_mode) {
        let present_latest = latest_frame.clone();
        let present_presenter = presenter.clone();
        let present_cancel = cancel.clone();
        let present_stop = pipeline_stop.clone();
        let present_fatal = pipeline_fatal.clone();
        let present_presented = presented_frames.clone();
        let present_app = app.clone();
        thread::spawn(move || {
            let mut last_seq = 0u64;
            let mut first_frame_emitted = false;
            loop {
                let frame = {
                    let (lock, cvar) = &*present_latest;
                    let mut guard = match lock.lock() {
                        Ok(value) => value,
                        Err(_) => break,
                    };
                    loop {
                        if present_cancel.load(Ordering::Relaxed)
                            || present_stop.load(Ordering::Relaxed)
                        {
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
                let result = match present_presenter.lock() {
                    Ok(mut guard) => match guard.as_mut() {
                        Some(active) => active.present_nv12(frame.as_frame()),
                        None => Ok(()),
                    },
                    Err(_) => Err("presenter lock failed".to_string()),
                };
                match result {
                    Ok(()) => {
                        present_presented.fetch_add(1, Ordering::Relaxed);
                        // 第一帧进了交换链才打开页面透明洞：此前洞后面是桌面，
                        // 启动瞬间会闪出终端/桌面内容。
                        if !first_frame_emitted {
                            first_frame_emitted = true;
                            let _ = present_app.emit("native-video-first-frame", ());
                        }
                    }
                    Err(error) => {
                        diag_log(&format!("PRESENT failed: {error}"));
                        if let Ok(mut fatal) = present_fatal.lock() {
                            *fatal = Some(format!("native present failed: {error}"));
                        }
                        return;
                    }
                }
            }
        });
        let decode_latest = latest_frame.clone();
        let decode_stop = pipeline_stop.clone();
        let decode_fatal = pipeline_fatal.clone();
        let decode_decoded = decoded_frames.clone();
        thread::spawn(move || {
            let mut decoder: Option<H264Decoder> = None;
            let mut seq = 0u64;
            while let Ok(message) = decode_rx.recv() {
                if decode_stop.load(Ordering::Relaxed) {
                    break;
                }
                if message.config {
                    if let Some(existing) = decoder.as_mut() {
                        existing.queue_sequence_header(&message.data);
                    } else {
                        match H264Decoder::new(width, height, &message.data) {
                            Ok(value) => decoder = Some(value),
                            Err(error) => {
                                if let Ok(mut fatal) = decode_fatal.lock() {
                                    *fatal = Some(format!("native decoder init failed: {error}"));
                                }
                                return;
                            }
                        }
                    }
                    continue;
                }
                let Some(active) = decoder.as_mut() else {
                    continue;
                };
                match active.decode(&message.data) {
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
                        if let Ok(mut fatal) = decode_fatal.lock() {
                            *fatal = Some(format!("native decode failed: {error}"));
                        }
                        return;
                    }
                }
            }
        });
    }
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
                      dropped: u64,
                      read_p95_ms: f64,
                      emit_p95_ms: f64,
                      read_per_sec: f64| {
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
                read_p95_ms,
                emit_p95_ms,
                read_per_sec,
            },
        );
        diag_log(&format!(
            "STATS packets={packets} decoded={} presented={} dropped={dropped} read_p95={read_p95_ms:.1}ms emit_p95={emit_p95_ms:.1}ms reads/s={read_per_sec:.1}",
            decoded_frames.load(Ordering::Relaxed),
            presented_frames.load(Ordering::Relaxed)
        ));
    };

    loop {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        // 解码/呈递线程的失败转为流错误，走统一清理与前端断开事件。
        if let Some(fatal) = pipeline_fatal
            .lock()
            .ok()
            .and_then(|mut guard| guard.take())
        {
            cleanup(&mut server);
            return Err(fatal);
        }
        let mut header = [0u8; PACKET_HEADER_SIZE];
        let mut header_filled = 0usize;
        while header_filled < header.len() {
            match stream.read(&mut header[header_filled..]) {
                Ok(0) => {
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
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    // server 进程已退出但 adb 隧道保持半开（无 FIN）时，read 会永远
                    // 超时空转：前端卡在最后一帧且控制全部失败。探测进程存活，退出即报错走恢复流。
                    if matches!(server.try_wait(), Ok(Some(_)) | Err(_)) {
                        diag_log("VIDEO read timeout: scrcpy server exited -> stream failed");
                        cleanup(&mut server);
                        return Err("scrcpy server 进程已退出，视频流中断".to_string());
                    }
                    continue;
                }
                Err(error) => {
                    diag_log(&format!("VIDEO read header ERROR {error}"));
                    cleanup(&mut server);
                    return Err(format!("read packet header failed: {error}"));
                }
            }
        }
        if header_filled < header.len() {
            break;
        }
        if header[0] & 0x80 != 0 {
            continue;
        }
        let Some(packet) = VideoPacketHeader::parse(&header) else {
            cleanup(&mut server);
            return Err("invalid media packet header".to_string());
        };
        let mut payload = vec![0u8; packet.size as usize];
        let mut payload_filled = 0usize;
        while payload_filled < payload.len() {
            match stream.read(&mut payload[payload_filled..]) {
                Ok(0) => {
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
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    if matches!(server.try_wait(), Ok(Some(_)) | Err(_)) {
                        diag_log("VIDEO read timeout: scrcpy server exited -> stream failed");
                        cleanup(&mut server);
                        return Err("scrcpy server 进程已退出，视频流中断".to_string());
                    }
                    continue;
                }
                Err(error) => {
                    diag_log(&format!("VIDEO read payload ERROR {error}"));
                    cleanup(&mut server);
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
            let gap = read_now.duration_since(prev).as_secs_f64() * 1000.0;
            // 超过 200ms 视为静止空档（编码器不出帧），不计入 p95，
            // 否则静止画面会把 p95 抬到百毫秒级，失去诊断意义。
            if gap <= 200.0 {
                read_intervals_ms.push(gap);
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

        if uses_native_pipeline(renderer_mode) {
            // 原生模式：包进解码队列，不再送往 WebCodecs emit 通道。
            let message = PacketMessage {
                config: packet.config,
                key: packet.key_frame,
                pts: packet.pts as i64,
                data: payload,
            };
            match decode_tx.try_send(message) {
                Ok(()) => {}
                Err(TrySendError::Full(message)) => {
                    // 解码跟不上时的背压统计。不丢 delta（保参考链），短暂阻塞
                    // 读取形成 TCP 背压；解码是纯 CPU 路径，正常远快于出帧率。
                    dropped += 1;
                    if decode_tx.send(message).is_err() {
                        cleanup(&mut server);
                        return Err("native decode worker stopped".to_string());
                    }
                }
                Err(TrySendError::Disconnected(_)) => {
                    cleanup(&mut server);
                    return Err("native decode worker stopped".to_string());
                }
            }
        } else {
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
                    // 永不丢帧：丢 delta 会破坏 H.264 参考链，解码器持续报错/输出坏帧
                    // 直到下一个关键帧，表现即"画面突然卡死"。改为短暂阻塞读取形成
                    // TCP 背压（与 scrcpy 客户端行为一致）。dropped 仅统计背压次数。
                    dropped += 1;
                    if sender.send(message).is_err() {
                        cleanup(&mut server);
                        return Err("video event worker stopped".to_string());
                    }
                }
                Err(TrySendError::Disconnected(_)) => {
                    cleanup(&mut server);
                    return Err("video event worker stopped".to_string());
                }
            }
        }

        if last_stats.elapsed() >= Duration::from_secs(2) {
            let window_secs = last_stats.elapsed().as_secs_f64();
            let read_p95 = p95_of(&mut read_intervals_ms);
            let stats_emit_count = emit_cost_samples.swap(0, Ordering::Relaxed);
            let stats_emit_total = emit_cost_ms_x1000.swap(0, Ordering::Relaxed);
            // 单包平均 emit 耗时（微秒）。p95 需要逐样本，这里用均值足够区分量级：
            // 若均值已在毫秒级以上，说明 JSON+base64 是抖动来源。
            let emit_avg_ms = if stats_emit_count > 0 {
                (stats_emit_total as f64 / stats_emit_count as f64) / 1000.0
            } else {
                0.0
            };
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
                read_p95,
                emit_avg_ms,
                (window_reads as f64) / window_secs.max(0.001),
            );
            read_intervals_ms.clear();
            window_reads = 0;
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
        p95_of(&mut read_intervals_ms),
        0.0,
        0.0,
    );
    diag_log(&format!(
        "STREAM END (video loop exited) packets={packet_count} cancel={}",
        cancel.load(Ordering::Relaxed)
    ));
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
    video_size: Arc<Mutex<Option<(u32, u32)>>>,
) -> Result<(isize, D3d11Presenter), String> {
    ensure_class()?;
    let class_name = wide(CLASS_NAME);
    // 顶层窗口用屏幕坐标：把父窗客户区坐标换算过去。
    let (screen_x, screen_y) = unsafe {
        let mut point = POINT { x, y };
        ClientToScreen(parent, &mut point);
        (point.x, point.y)
    };
    let hwnd = unsafe {
        CreateWindowExW(
            video_surface_ex_style(),
            class_name.as_ptr(),
            std::ptr::null(),
            (WS_POPUP | WS_VISIBLE | WS_CLIPSIBLINGS | WS_CLIPCHILDREN) as u32,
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
        ShowWindow(hwnd, SW_SHOW);
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            screen_x,
            screen_y,
            width as i32,
            height as i32,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
    install_parent_tracker(parent, hwnd, x, y, width, height, presenter_slot, video_size);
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
    state
        .presenter
        .lock()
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
    run_on_ui_thread(app, move || {
        {
            let mut guard = presenter_slot
                .lock()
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
    // stop_stream 会 join 读线程（可能等 socket 超时），放在调用线程执行，
    // 避免卡住主线程消息泵。
    stop_stream(state);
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
                if let Ok(mut presenter_guard) = state.presenter.lock() {
                    if let Some(presenter) = presenter_guard.as_mut() {
                        presenter.resize(width, height)?;
                    }
                }
                set_fallback_reason(&state, None);
                arm_surface_input(&state);
                let parent = parent_hwnd(&window).map(|value| value as isize).unwrap_or(0);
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
    let create_video_size = state.video_size.clone();
    let created = run_on_ui_thread(&app, move || {
        let parent = parent_hwnd(&create_window)?;
        let (value, presenter) = create_surface_under(
            parent,
            x,
            y,
            width,
            height,
            create_presenter_slot,
            create_video_size,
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
    arm_surface_input(&state);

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
    if let Ok(mut presenter) = state.presenter.lock() {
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
            Some(CompactLayout {
                titlebar_h,
                rail_w,
                footer_h,
            })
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
    let stream_mode = if uses_native_pipeline(configured_mode) && !has_presenter {
        if let Ok(mut reason) = state.fallback_reason.lock() {
            *reason = Some("native surface missing".to_string());
        }
        RendererMode::WebCodecsFallback
    } else {
        configured_mode
    };
    diag_log(&format!(
        "RENDERER configured={configured_mode:?} has_presenter={has_presenter} -> stream_mode={stream_mode:?} fallback_reason={:?}",
        state.fallback_reason.lock().ok().and_then(|g| g.clone())
    ));
    let error_app = app.clone();
    let error_cancel = cancel.clone();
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
            diag_log(&format!("STREAM FAILED: {error}"));
            eprintln!("native scrcpy stream stopped: {error}");
            // 非主动停止时通知前端，避免界面停留在"看似可操作"的死流状态。
            if !error_cancel.load(Ordering::Relaxed) {
                let _ = error_app.emit("native-video-error", error);
            }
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
    // 兜底：设备端若残留未松开的指针（丢过一次 up），后续所有触摸都会被系统丢弃，
    // 表现即"完全无法触屏"。新的 DOWN 到来前先给残留指针补发 UP。
    if action_value == ACTION_DOWN {
        let stale: Vec<i64> = match state.active_touches.lock() {
            Ok(mut guard) => guard.drain().collect(),
            Err(_) => Vec::new(),
        };
        for id in stale {
            let release = inject_touch(
                ACTION_UP,
                id,
                x,
                y,
                width as u16,
                height as u16,
                0,
                0,
                0,
            );
            let _ = send_control_bytes(&state.control, &release);
        }
    }
    // 对齐 scrcpy 虚拟手指模式（Ctrl/Shift+左键）：action_button 与 buttons
    // 均为 0，pressure down/move=1.0、up=0。带 BUTTON_PRIMARY 会让 Android
    // 把它当鼠标按钮事件而非手指触摸，影响桌面翻页等手势的 fling 判定。
    let message = inject_touch(
        action_value,
        pointer_id,
        x,
        y,
        width as u16,
        height as u16,
        if active { 0xffff } else { 0 },
        0,
        0,
    );
    send_control_or_reset(&state.control, &message)?;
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
    send_control_or_reset(&state.control, &message)?;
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
    // 仅可打印 ASCII（0x20..=0x7e）能走 INJECT_TEXT；换行/制表符/中文等 server
    // 无法映射，会抛异常并关闭控制通道，必须走剪贴板粘贴（与 Cove 一致）。
    !text.bytes().all(|byte| (0x20..=0x7e).contains(&byte))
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
        send_control_or_reset(&state.control, &message)?;
    } else {
        let message = inject_text(&text);
        send_control_or_reset(&state.control, &message)?;
    }
    Ok(true)
}

#[tauri::command]
pub fn device_console_native_scroll(
    state: tauri::State<'_, NativeSurfaceState>,
    x: i32,
    y: i32,
    hscroll: i32,
    vscroll: i32,
) -> Result<bool, String> {
    let (width, height) = state
        .video_size
        .lock()
        .map_err(|_| "video size state lock failed".to_string())?
        .ok_or_else(|| "video size is not available".to_string())?;
    let message = inject_scroll(x, y, width as u16, height as u16, hscroll, vscroll, BUTTON_NONE);
    send_control_or_reset(&state.control, &message)?;
    Ok(true)
}

#[tauri::command]
pub fn device_console_expand_panel(
    state: tauri::State<'_, NativeSurfaceState>,
    kind: String,
) -> Result<bool, String> {
    let message: Vec<u8> = match kind.as_str() {
        "notification" => expand_notification_panel().to_vec(),
        "settings" => expand_settings_panel().to_vec(),
        "collapse" => collapse_panels().to_vec(),
        other => return Err(format!("unsupported panel kind: {other}")),
    };
    send_control_or_reset(&state.control, &message)?;
    Ok(true)
}

#[tauri::command]
pub fn device_console_set_screen_power(
    state: tauri::State<'_, NativeSurfaceState>,
    on: bool,
) -> Result<bool, String> {
    let message = set_screen_power_mode(on);
    send_control_or_reset(&state.control, &message)?;
    Ok(true)
}

#[tauri::command]
pub fn device_console_rotate_device(
    state: tauri::State<'_, NativeSurfaceState>,
) -> Result<bool, String> {
    let message = rotate_device();
    send_control_or_reset(&state.control, &message)?;
    Ok(true)
}

#[tauri::command]
pub fn device_console_get_clipboard(
    state: tauri::State<'_, NativeSurfaceState>,
) -> Result<bool, String> {
    // 触发设备把当前剪贴板发回（device->host 消息），并先模拟一次复制。
    let message = get_clipboard(COPY_KEY_COPY);
    send_control_or_reset(&state.control, &message)?;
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
    use device_console_host_windows::scrcpy_control::{
        TYPE_INJECT_KEYCODE, TYPE_INJECT_TOUCH_EVENT,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        WS_EX_NOACTIVATE, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    };

    #[test]
    fn video_surface_ex_style_avoids_topmost_which_breaks_dxgi_swap_chain() {
        let style = video_surface_ex_style();
        assert_eq!(style & WS_EX_TOPMOST, 0);
        // 覆盖层自己收鼠标注入触摸（跨进程穿透对 WebView2 无效），不能带
        // WS_EX_TRANSPARENT。
        assert_eq!(style & WS_EX_TRANSPARENT, 0);
        assert_ne!(style & WS_EX_NOACTIVATE, 0);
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

        let outcome = create_surface_under(
            parent,
            0,
            0,
            195,
            439,
            Arc::new(Mutex::new(None)),
            Arc::new(Mutex::new(None)),
        );
        let result = match &outcome {
            Ok((hwnd, _presenter)) => {
                uninstall_parent_tracker();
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
