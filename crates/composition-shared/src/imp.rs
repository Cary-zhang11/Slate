use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use windows::core::Interface;
use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice2, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::{IDXGIAdapter, IDXGIDevice};

/// 主窗合成树。字段持有所有 COM 对象：target 或 root 一旦释放，
/// 合成树与窗口解绑，整窗变透明（实验提交 3cd21f6）。
pub struct CompositionContext {
    parent_hwnd: isize,
    _d3d_device: ID3D11Device,
    dcomp_device: IDCompositionDevice,
    _target: IDCompositionTarget,
    _root: IDCompositionVisual,
    video_visual: IDCompositionVisual,
    web_visual: IDCompositionVisual,
}

// SAFETY: 见 crate 文档的线程规则。DComp 对象是自由线程 COM 对象，
// 本结构只在主 UI 线程提交；跨线程只读取 visual 引用。
unsafe impl Send for CompositionContext {}
unsafe impl Sync for CompositionContext {}

impl CompositionContext {
    /// 合成树所属的主窗 HWND。
    pub fn parent_hwnd(&self) -> isize {
        self.parent_hwnd
    }

    pub fn dcomp_device(&self) -> &IDCompositionDevice {
        &self.dcomp_device
    }

    /// DComp 设备背后的 D3D11 device。交换链用它创建，保证 SetContent
    /// 的内容与合成树同源（跨 device 的交换链 SetContent 不报错但可能不渲染）。
    pub fn d3d_device(&self) -> &ID3D11Device {
        &self._d3d_device
    }

    /// 视频交换链挂载点（下层）。
    pub fn video_visual(&self) -> &IDCompositionVisual {
        &self.video_visual
    }

    /// WebView2 `SetRootVisualTarget` 挂载点（上层）。
    pub fn web_visual(&self) -> &IDCompositionVisual {
        &self.web_visual
    }

    /// 提交合成树改动。WebView2 设置 visual target、导航、视频 `SetContent`
    /// 之后都必须提交才会生效（实验提交 528f70c）。
    pub fn commit(&self) -> Result<(), String> {
        unsafe { self.dcomp_device.Commit() }.map_err(|e| format!("DComp Commit 失败: {e}"))
    }

    fn build(hwnd: isize) -> Result<Self, String> {
        if hwnd == 0 {
            return Err("主窗 HWND 为空".into());
        }
        let d3d_device = create_d3d_device()?;
        let dxgi_device: IDXGIDevice = d3d_device
            .cast()
            .map_err(|e| format!("取 IDXGIDevice 失败: {e}"))?;
        let dcomp_device: IDCompositionDevice = unsafe { DCompositionCreateDevice2(&dxgi_device) }
            .map_err(|e| format!("DCompositionCreateDevice2 失败: {e}"))?;
        let target = unsafe { dcomp_device.CreateTargetForHwnd(HWND(hwnd as _), true) }
            .map_err(|e| format!("CreateTargetForHwnd({hwnd:#x}) 失败: {e}"))?;
        let root = unsafe { dcomp_device.CreateVisual() }
            .map_err(|e| format!("创建根 visual 失败: {e}"))?;
        let video_visual = unsafe { dcomp_device.CreateVisual() }
            .map_err(|e| format!("创建视频 visual 失败: {e}"))?;
        let web_visual = unsafe { dcomp_device.CreateVisual() }
            .map_err(|e| format!("创建网页 visual 失败: {e}"))?;
        unsafe {
            target
                .SetRoot(&root)
                .map_err(|e| format!("SetRoot 失败: {e}"))?;
            root.AddVisual(&video_visual, false, None::<&IDCompositionVisual>)
                .map_err(|e| format!("挂视频 visual 失败: {e}"))?;
            root.AddVisual(&web_visual, true, Some(&video_visual))
                .map_err(|e| format!("挂网页 visual 失败: {e}"))?;
        }
        let context = Self {
            parent_hwnd: hwnd,
            _d3d_device: d3d_device,
            dcomp_device,
            _target: target,
            _root: root,
            video_visual,
            web_visual,
        };
        context.commit()?;
        Ok(context)
    }
}

fn create_d3d_device() -> Result<ID3D11Device, String> {
    let mut last_error = String::new();
    for driver in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
        match try_create_d3d_device(driver) {
            Ok(device) => return Ok(device),
            Err(e) => last_error = format!("{driver:?}: {e}"),
        }
    }
    Err(format!("D3D11CreateDevice 失败: {last_error}"))
}

fn try_create_d3d_device(driver: D3D_DRIVER_TYPE) -> windows::core::Result<ID3D11Device> {
    let mut device = None;
    unsafe {
        D3D11CreateDevice(
            None::<&IDXGIAdapter>,
            driver,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
    }
    device.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_POINTER))
}

static ENABLED: AtomicBool = AtomicBool::new(false);
static CONTEXT: Mutex<Option<Arc<CompositionContext>>> = Mutex::new(None);

/// 打开合成模式。须在任何 webview 创建前调用（应用 `run()` 开头）。
pub fn enable() {
    ENABLED.store(true, Ordering::SeqCst);
}

pub fn is_enabled() -> bool {
    ENABLED.load(Ordering::SeqCst)
}

/// 已建好的合成树。
pub fn get() -> Option<Arc<CompositionContext>> {
    CONTEXT.lock().ok().and_then(|slot| slot.clone())
}

/// 以 `hwnd` 惰性建树。
///
/// - 未 [`enable`]：`Ok(None)`，调用方走 HWND 模式。
/// - 树已绑定到同一窗口：返回同一实例。
/// - 树已绑定到其他窗口：`Ok(None)`，只有第一个窗口（主窗）走合成。
/// - 建树失败：`Err`，调用方应回落 HWND 模式并记录原因。
pub fn get_or_init(hwnd: isize) -> Result<Option<Arc<CompositionContext>>, String> {
    if !is_enabled() {
        return Ok(None);
    }
    let mut slot = CONTEXT.lock().map_err(|_| "合成上下文锁已中毒".to_string())?;
    if let Some(existing) = slot.as_ref() {
        return Ok((existing.parent_hwnd == hwnd).then(|| existing.clone()));
    }
    let context = Arc::new(CompositionContext::build(hwnd)?);
    *slot = Some(context.clone());
    Ok(Some(context))
}

/// 提交已建好的合成树；未建树时为空操作。
pub fn commit() -> Result<(), String> {
    match get() {
        Some(context) => context.commit(),
        None => Ok(()),
    }
}

#[cfg(test)]
fn reset_for_test() {
    ENABLED.store(false, Ordering::SeqCst);
    *CONTEXT.lock().unwrap() = None;
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::w;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_OVERLAPPEDWINDOW,
    };

    fn hidden_window() -> HWND {
        let module = unsafe { GetModuleHandleW(None) }.unwrap();
        unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!("composition-shared test"),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                320,
                240,
                None,
                None,
                Some(module.into()),
                None,
            )
        }
        .unwrap()
    }

    // 全局状态，必须在一个测试里顺序验证。
    #[test]
    fn lifecycle_binds_first_window_only() {
        reset_for_test();
        let main = hidden_window();
        let other = hidden_window();

        assert!(get_or_init(main.0 as isize).unwrap().is_none(), "未 enable 不得建树");
        assert!(get().is_none());

        enable();
        let first = get_or_init(main.0 as isize)
            .expect("建树失败")
            .expect("enable 后应建树");
        assert_eq!(first.parent_hwnd(), main.0 as isize);

        let again = get_or_init(main.0 as isize).unwrap().unwrap();
        assert!(Arc::ptr_eq(&first, &again), "同一窗口应返回同一实例");

        assert!(
            get_or_init(other.0 as isize).unwrap().is_none(),
            "第二个窗口不得绑定合成树"
        );
        assert!(Arc::ptr_eq(&get().unwrap(), &first));
        commit().expect("提交失败");

        drop((first, again));
        reset_for_test();
        unsafe {
            let _ = DestroyWindow(main);
            let _ = DestroyWindow(other);
        }
    }

    #[test]
    fn rejects_null_hwnd() {
        assert!(CompositionContext::build(0).is_err());
    }
}
