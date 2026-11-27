//! 主窗 DirectComposition 合成树的进程级共享上下文。
//!
//! 合成树结构（spec 第 5 节）：
//!
//! ```text
//! target(主窗 HWND, topmost) -> root
//!    ├─ video_visual  视频交换链（下层）
//!    └─ web_visual    WebView2 合成控制器（上层，背景透明）
//! ```
//!
//! 使用分两段：应用启动时 [`enable`] 只打开开关；wry 创建主窗 webview 时
//! [`get_or_init`] 以该窗口惰性建树。tauri 先建配置窗口、后跑 `setup`，
//! 所以不能在 `setup` 里建树。
//!
//! 线程规则：[`get_or_init`] 与 [`commit`] 只在主 UI 线程调用。COM 对象
//! 放在全局 `Mutex` 里需要 `Send`，但 DComp device 按创建线程使用，
//! 其他线程只能借用 visual 引用做 `SetContent` 等只读挂接，提交仍回主线程。

#[cfg(windows)]
mod imp;

#[cfg(windows)]
pub use imp::*;
