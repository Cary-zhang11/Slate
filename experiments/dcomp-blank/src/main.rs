//! 空白页验证：透明 WebView2 合成控制器盖在 DirectComposition 交换链上。
//!
//! 用于 ADR 0004 第 8 条止损点。窗口下半部分透出洋红色交换链，
//! 上半部分是白色 HTML 面板，含输入框和按钮，用于验证点击与中文输入。

use std::cell::RefCell;

use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2CompositionController, ICoreWebView2Controller, ICoreWebView2Controller2,
    ICoreWebView2Environment, ICoreWebView2Environment3, COREWEBVIEW2_COLOR,
    COREWEBVIEW2_MOUSE_EVENT_KIND,
    COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_NONE,
    COREWEBVIEW2_MOUSE_EVENT_KIND_LEFT_BUTTON_DOWN,
    COREWEBVIEW2_MOUSE_EVENT_KIND_LEFT_BUTTON_UP, COREWEBVIEW2_MOUSE_EVENT_KIND_MOVE,
    COREWEBVIEW2_MOUSE_EVENT_KIND_WHEEL, COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC,
};
use webview2_com::{
    CreateCoreWebView2CompositionControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler,
};
use webview2_com_sys::Microsoft::Web::WebView2::Win32::CreateCoreWebView2EnvironmentWithOptions;
use windows::core::{w, Interface, Result as WinResult};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11RenderTargetView,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11_VIEWPORT,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice2, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, IDXGIAdapter, IDXGIFactory2, IDXGISwapChain1,
    DXGI_CREATE_FACTORY_FLAGS, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
    DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect, GetMessageW, LoadCursorW,
    PostQuitMessage, RegisterClassW, ShowWindow, TranslateMessage, IDC_ARROW, CS_HREDRAW, CS_VREDRAW,
    MSG, SW_SHOW, WM_DESTROY, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_SIZE, WNDCLASSW, WS_EX_NOREDIRECTIONBITMAP, WS_OVERLAPPEDWINDOW,
};

const WIDTH: u32 = 800;
const HEIGHT: u32 = 600;

struct App {
    hwnd: HWND,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    swap_chain: IDXGISwapChain1,
    render_target: ID3D11RenderTargetView,
    dcomp_device: IDCompositionDevice,
    // 必须持有：IDCompositionTarget 一旦释放，合成树与窗口解绑，窗口变透明。
    _dcomp_target: IDCompositionTarget,
    _root: IDCompositionVisual,
    webview_visual: IDCompositionVisual,
    controller: Option<ICoreWebView2CompositionController>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn main() {
    let _com = unsafe { CoInitializeEx(Some(std::ptr::null_mut()), COINIT_APARTMENTTHREADED) };

    let app = create_app().expect("create app");
    APP.with(|slot| *slot.borrow_mut() = Some(app));

    // APP 就位后再画第一帧，确保窗口一出现就有洋红背景。
    render_magenta();

    create_webview();

    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    APP.with(|slot| *slot.borrow_mut() = None);
    unsafe { CoUninitialize() };
}

fn create_app() -> WinResult<App> {
    let module = unsafe { GetModuleHandleW(None)? };
    let instance = HINSTANCE(module.0);
    let class_name = w!("DcompBlankWindow");
    let class = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(wnd_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: instance,
        hIcon: windows::Win32::UI::WindowsAndMessaging::HICON::default(),
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW)? },
        hbrBackground: windows::Win32::Graphics::Gdi::HBRUSH::default(),
        lpszMenuName: windows::core::PCWSTR::null(),
        lpszClassName: class_name,
    };
    unsafe { RegisterClassW(&class) };

    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP,
            class_name,
            w!("DirectComposition 空白页验证"),
            WS_OVERLAPPEDWINDOW,
            100,
            100,
            WIDTH as i32,
            HEIGHT as i32,
            None,
            None,
            Some(instance),
            None,
        )?
    };

    let mut device = None;
    let mut context = None;
    let mut feature = D3D_FEATURE_LEVEL_11_0;
    unsafe {
        D3D11CreateDevice(
            None::<&IDXGIAdapter>,
            D3D_DRIVER_TYPE_HARDWARE,
            windows::Win32::Foundation::HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut device),
            Some(&mut feature),
            Some(&mut context),
        )?;
    }
    let device = device.unwrap();
    let context = context.unwrap();

    let factory: IDXGIFactory2 = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))? };
    let desc = DXGI_SWAP_CHAIN_DESC1 {
        Width: WIDTH,
        Height: HEIGHT,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        Stereo: false.into(),
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: 2,
        Scaling: DXGI_SCALING_STRETCH,
        SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
        AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
        Flags: 0,
    };
    let swap_chain = unsafe {
        factory.CreateSwapChainForComposition(&device, &desc, None::<&windows::Win32::Graphics::Dxgi::IDXGIOutput>)?
    };

    let texture: windows::Win32::Graphics::Direct3D11::ID3D11Texture2D = unsafe {
        swap_chain.GetBuffer(0)?
    };
    let mut render_target = None;
    unsafe {
        device.CreateRenderTargetView(&texture, None, Some(&mut render_target))?;
    }
    let render_target = render_target.unwrap();

    // 关联 D3D11 的 DXGI device：DComp 需要共享同一渲染设备才能呈现交换链。
    let dxgi_device: windows::Win32::Graphics::Dxgi::IDXGIDevice = device.cast()?;
    let dcomp_device: IDCompositionDevice =
        unsafe { DCompositionCreateDevice2(&dxgi_device)? };
    let dcomp_target: IDCompositionTarget = unsafe { dcomp_device.CreateTargetForHwnd(hwnd, true)? };
    let root: IDCompositionVisual = unsafe { dcomp_device.CreateVisual()? };
    unsafe { dcomp_target.SetRoot(&root)? };

    let video_visual: IDCompositionVisual = unsafe { dcomp_device.CreateVisual()? };
    unsafe {
        video_visual.SetContent(&swap_chain)?;
        root.AddVisual(&video_visual, false, None::<&IDCompositionVisual>)?;
    }

    let webview_visual: IDCompositionVisual = unsafe { dcomp_device.CreateVisual()? };
    unsafe {
        root.AddVisual(&webview_visual, true, Some(&video_visual))?;
        dcomp_device.Commit()?;
    }

    unsafe { ShowWindow(hwnd, SW_SHOW) };

    Ok(App {
        hwnd,
        device,
        context,
        swap_chain,
        render_target,
        dcomp_device,
        _dcomp_target: dcomp_target,
        _root: root,
        webview_visual,
        controller: None,
    })
}

fn create_webview() {
    let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
        |error_code, env| {
            if error_code.is_err() {
                panic!("environment creation failed: {error_code:?}");
            }
            let env: ICoreWebView2Environment = env.unwrap();
            let env3: ICoreWebView2Environment3 = env.cast()?;

            let composed =
                CreateCoreWebView2CompositionControllerCompletedHandler::create(Box::new(
                    move |error_code, controller| {
                        if error_code.is_err() {
                            panic!("composition controller failed: {error_code:?}");
                        }
                        let controller = controller.unwrap();
                        let visual = APP.with(|slot| {
                            slot.borrow()
                                .as_ref()
                                .unwrap()
                                .webview_visual
                                .clone()
                        });
                        unsafe { controller.SetRootVisualTarget(&visual)? };

                        let controller2: ICoreWebView2Controller2 = controller.cast()?;
                        unsafe {
                            controller2.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR {
                                R: 0,
                                G: 0,
                                B: 0,
                                A: 0,
                            })?
                        };

                        let base: ICoreWebView2Controller = controller.cast()?;
                        let hwnd = APP.with(|slot| slot.borrow().as_ref().unwrap().hwnd);
                        let mut rect = RECT::default();
                        unsafe { GetClientRect(hwnd, &mut rect)? };
                        unsafe {
                            base.SetBounds(RECT {
                                left: 0,
                                top: 0,
                                right: rect.right / 2,
                                bottom: rect.bottom,
                            })?;
                            base.SetIsVisible(true)?;
                        }

                        let webview = unsafe { base.CoreWebView2()? };
                        let html = r#"<body style="margin:0;background:transparent;font:16px sans-serif">
<div style="padding:12px;background:rgba(255,255,255,.96)">
<input id="t" placeholder="在此输入中文" style="width:60%;font-size:18px">
<button onclick="click_out.textContent='已点击 '+Date.now()" style="font-size:16px">点我</button>
<div id="click_out" style="font-size:22px;color:#c00;font-weight:bold">未点击</div>
<div id="log" style="font-size:18px;min-height:24px"></div>
</div>
<script>
const t=document.getElementById('t'), log=document.getElementById('log');
['compositionstart','compositionupdate','compositionend','input']
  .forEach(e=>t.addEventListener(e,ev=>log.textContent=e+': '+(ev.data??t.value)));
document.addEventListener('click',e=>click_out.textContent='已点击 '+e.clientX+','+e.clientY);
document.addEventListener('pointerdown',e=>window.__pd=performance.now());
</script>
</body>"#;
                        let html_wide: Vec<u16> = html
                            .encode_utf16()
                            .chain(std::iter::once(0))
                            .collect();
                        unsafe {
                            webview.NavigateToString(windows::core::PCWSTR(html_wide.as_ptr()))?
                        };
                        // WebView2 往 visual 写内容后需要 Commit 才能生效。
                        let dcomp = APP.with(|slot| {
                            slot.borrow().as_ref().unwrap().dcomp_device.clone()
                        });
                        let _ = unsafe { dcomp.Commit() };

                        APP.with(|slot| {
                            slot.borrow_mut().as_mut().unwrap().controller = Some(controller);
                        });
                        Ok(())
                    },
                ));

            let hwnd = APP.with(|slot| slot.borrow().as_ref().unwrap().hwnd);
            unsafe { env3.CreateCoreWebView2CompositionController(hwnd, &composed)? };
            Ok(())
        },
    ));

    unsafe {
        CreateCoreWebView2EnvironmentWithOptions(None, None, None, &handler)
            .expect("create environment failed");
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        WM_SIZE => {
            render_magenta();
            LRESULT(0)
        }
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEWHEEL => {
            let controller = APP.with(|slot| slot.borrow().as_ref().and_then(|a| a.controller.clone()));
            if let Some(controller) = controller {
                let x = (lparam.0 & 0xffff) as i16 as i32;
                let y = ((lparam.0 >> 16) & 0xffff) as i16 as i32;
                let kind: COREWEBVIEW2_MOUSE_EVENT_KIND = match message {
                    WM_MOUSEMOVE => COREWEBVIEW2_MOUSE_EVENT_KIND_MOVE,
                    WM_LBUTTONDOWN => COREWEBVIEW2_MOUSE_EVENT_KIND_LEFT_BUTTON_DOWN,
                    WM_LBUTTONUP => COREWEBVIEW2_MOUSE_EVENT_KIND_LEFT_BUTTON_UP,
                    WM_MOUSEWHEEL => COREWEBVIEW2_MOUSE_EVENT_KIND_WHEEL,
                    _ => unreachable!(),
                };
                let data = if message == WM_MOUSEWHEEL {
                    ((wparam.0 >> 16) as i16 as u32) & 0xffff0000
                } else {
                    0
                };
                // 合成模式下 WebView2 无子窗口，键盘焦点须由宿主显式转移。
                if message == WM_LBUTTONDOWN {
                    if let Ok(base) = controller.cast::<ICoreWebView2Controller>() {
                        let _ = unsafe {
                            base.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC)
                        };
                    }
                }
                let _ = unsafe {
                    controller.SendMouseInput(
                        kind,
                        COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_NONE,
                        data,
                        POINT { x, y },
                    )
                };
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

fn render_magenta() {
    APP.with(|slot| {
        let slot = slot.borrow();
        let app = match slot.as_ref() {
            Some(app) => app,
            None => return,
        };
        unsafe {
            let rtv = &app.render_target;
            app.context
                .ClearRenderTargetView(rtv, &[1.0, 0.0, 1.0, 1.0]);
            let mut rect = RECT::default();
            GetClientRect(app.hwnd, &mut rect).ok();
            let viewport = D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: rect.right as f32,
                Height: rect.bottom as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            };
            app.context.RSSetViewports(Some(&[viewport]));
            let _ = app.swap_chain.Present(1, windows::Win32::Graphics::Dxgi::DXGI_PRESENT(0));
            let _ = app.dcomp_device.Commit();
        }
    });
}
