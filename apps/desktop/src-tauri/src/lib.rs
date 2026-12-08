use device_console_domain::capability::CapabilityState;
use device_console_mcp_bridge::manifest::ToolManifest;
use serde::Serialize;
use tauri::Manager;

#[cfg(target_os = "windows")]
mod media;
mod accessibility;
mod app_control;
mod avd_manager;
mod device_discovery;
mod device_logs;
mod diagnostics;
mod mcp_ipc;
mod mcp_session;
mod project_build;
mod recording;
mod screenshot;
mod scrcpy_tools;
mod service;
#[cfg(target_os = "windows")]
mod mirror_control_queue;
#[cfg(any(target_os = "windows", test))]
mod video_packet_queue;
mod video_profile;
#[cfg(target_os = "windows")]
mod video_surface;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AppStatus {
    name: String,
    phase: String,
    devices_ready: bool,
    live_mirror_supported: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct FeatureStatus {
    mcp_enabled: bool,
    trusted_projects: usize,
    active_sessions: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CapabilityView {
    name: String,
    state: String,
    reason: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ToolView {
    name: String,
    scope: String,
    description: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ToolManifestView {
    version: u32,
    tools: Vec<ToolView>,
}

fn capability_view(name: &str, capability: &CapabilityState) -> CapabilityView {
    let state = match capability {
        CapabilityState::Unknown { .. } => "unknown",
        CapabilityState::Supported => "supported",
        CapabilityState::Ready => "ready",
        CapabilityState::Unsupported { .. } => "unsupported",
        CapabilityState::PermissionRequired { .. } => "permissionRequired",
        CapabilityState::VersionLimited { .. } => "versionLimited",
    };
    CapabilityView {
        name: name.to_string(),
        state: state.to_string(),
        reason: capability.reason().unwrap_or("").to_string(),
    }
}

#[cfg(target_os = "windows")]
fn host_capability_views() -> Vec<CapabilityView> {
    let readiness =
        device_console_host_windows::readiness::WindowsHostReadiness::live_preview_verified();
    vec![
        capability_view("mediaEmbed", &readiness.media_embed),
        capability_view("input", &readiness.input),
        capability_view("ime", &readiness.ime),
        capability_view("adbCoexistence", &readiness.adb_coexistence),
        capability_view("packageInstall", &readiness.package_install),
    ]
}

#[cfg(target_os = "macos")]
fn host_capability_views() -> Vec<CapabilityView> {
    let readiness = device_console_host_macos::readiness::MacHostReadiness::blind_development();
    vec![
        capability_view("androidDevice", &readiness.android_device),
        capability_view("androidSimulator", &readiness.android_simulator),
        capability_view("iosDevice", &readiness.ios_device),
        capability_view("iosSimulator", &readiness.ios_simulator),
        capability_view("media", &readiness.media),
        capability_view("input", &readiness.input),
        capability_view("packageInstall", &readiness.package_install),
    ]
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn host_capability_views() -> Vec<CapabilityView> {
    vec![CapabilityView {
        name: "host".to_string(),
        state: "unknown".to_string(),
        reason: "unsupported host platform".to_string(),
    }]
}

#[tauri::command]
fn device_console_status() -> AppStatus {
    AppStatus {
        name: "Device Console".to_string(),
        phase: if cfg!(windows) {
            "live-preview-controlled"
        } else {
            "android-adb-preview"
        }
        .to_string(),
        devices_ready: cfg!(windows),
        live_mirror_supported: cfg!(windows),
    }
}

#[tauri::command]
fn device_console_features() -> FeatureStatus {
    FeatureStatus {
        mcp_enabled: false,
        trusted_projects: 0,
        active_sessions: 0,
    }
}

#[tauri::command]
fn device_console_capabilities() -> Vec<CapabilityView> {
    host_capability_views()
}

#[tauri::command]
fn device_console_tools() -> ToolManifestView {
    let manifest = ToolManifest::standard().expect("static tool manifest");
    let tools = manifest
        .names()
        .into_iter()
        .filter_map(|name| {
            manifest.find(name).map(|tool| ToolView {
                name: name.to_string(),
                scope: tool.required_scope().to_string(),
                description: tool.description().to_string(),
            })
        })
        .collect();
    ToolManifestView {
        version: manifest.version(),
        tools,
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct BridgePathView {
    path: String,
    exists: bool,
}

/// Locate the MCP bridge binary shipped next to the desktop executable. The
/// "connect agent" pane embeds this real path into per-agent config snippets
/// instead of a hard-coded install location.
#[tauri::command]
fn device_console_mcp_bridge_path() -> Result<BridgePathView, String> {
    let exe = std::env::current_exe().map_err(|e| format!("current exe: {e}"))?;
    let dir = exe
        .parent()
        .ok_or_else(|| "executable has no parent directory".to_string())?;
    let name = if cfg!(windows) {
        "device-console-mcp-bridge.exe"
    } else {
        "device-console-mcp-bridge"
    };
    let path = dir.join(name);
    Ok(BridgePathView {
        exists: path.is_file(),
        path: path.to_string_lossy().to_string(),
    })
}

/// Read the MCP master switch so the GUI reflects the real server state.
#[tauri::command]
fn device_console_mcp_enabled() -> bool {
    mcp_ipc::mcp_enabled()
}

/// Toggle the MCP master switch; while off every IPC tool call is rejected
/// with a readable reason instead of being executed.
#[tauri::command]
fn device_console_mcp_set_enabled(state: tauri::State<'_, service::CommandServiceState>, enabled: bool) -> bool {
    mcp_ipc::set_mcp_enabled(enabled);
    state.notify_mcp_switch_changed();
    mcp_ipc::mcp_enabled()
}

#[cfg(target_os = "windows")]
#[tauri::command]
fn device_console_minimize_window(window: tauri::Window) -> Result<(), String> {
    use raw_window_handle::HasWindowHandle;

    let handle = window.window_handle().map_err(|e| e.to_string())?;
    let hwnd = match handle.as_raw() {
        raw_window_handle::RawWindowHandle::Win32(h) => h.hwnd.get() as isize,
        _ => return Err("unsupported window handle".to_string()),
    };

    // A sync `#[tauri::command]` runs on the main (event-loop) thread. A
    // synchronous ShowWindow(SW_MINIMIZE) from that thread gets reverted by
    // tao's own window-flag tracking, so minimize from a dedicated thread —
    // mirroring the cross-process call that is known to work for this
    // undecorated WS_POPUP window.
    std::thread::spawn(move || unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow;
        // SW_MINIMIZE = 6
        ShowWindow(hwnd as _, 6);
    });

    eprintln!("[minimize] hwnd = {hwnd:#x} requested");
    Ok(())
}

#[tauri::command]
fn device_console_set_video_popup_covered(covered: bool) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        video_surface::set_video_popup_covered(covered)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = covered;
        Ok(())
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // 必须早于配置窗口的 webview 创建（tauri 先建窗口后跑 setup）。
    #[cfg(target_os = "windows")]
    if video_surface::enable_composition_from_env() {
        eprintln!("[renderer] DirectComposition 合成模式已开启");
    }

    let builder = tauri::Builder::default();
    #[cfg(target_os = "windows")]
    let builder = builder
        .on_page_load(|webview, payload| {
            if webview.label() == "main"
                && matches!(payload.event(), tauri::webview::PageLoadEvent::Started)
            {
                // A full WebView reload doesn't unmount React. Discard the old dialog's hold.
                let _ = video_surface::set_video_popup_covered(false);
            }
        })
        .manage(media::ScrcpyState::default())
        .manage(video_surface::NativeSurfaceState::default());
    builder
        .manage(service::CommandServiceState::default())
        .manage(accessibility::AccessibilityState::default())
        .manage(avd_manager::AvdState::default())
        .invoke_handler(tauri::generate_handler![
            device_console_status,
            device_console_features,
            device_console_capabilities,
            device_console_tools,
            device_console_mcp_bridge_path,
            device_console_mcp_enabled,
            device_console_mcp_set_enabled,
            service::device_console_mcp_status,
            mcp_ipc::device_console_mcp_self_test,
            #[cfg(target_os = "windows")]
            device_console_minimize_window,
            device_discovery::device_console_list_devices,
            device_discovery::device_console_device_info,
            device_discovery::device_console_list_apps,
            device_discovery::device_console_list_apps_detailed,
            diagnostics::device_console_export_diagnostics,
            app_control::device_console_resolve_app,
            app_control::device_console_launch_app,
            app_control::device_console_stop_app,
            app_control::device_console_install_app,
            app_control::device_console_uninstall_app,
            screenshot::device_console_capture_screenshot,
            screenshot::device_console_reveal_in_folder,
            screenshot::device_console_retry_screenshot_copy,
            screenshot::device_console_show_saved_media,
            recording::device_console_record_screen,
            recording::device_console_recording_support,
            accessibility::device_console_accessibility_snapshot,
            avd_manager::device_console_list_avds,
            avd_manager::device_console_start_avd,
            avd_manager::device_console_stop_avd,
            avd_manager::device_console_stop_emulator,
            avd_manager::device_console_virtualization_status,
            device_logs::device_console_device_logs,
            project_build::device_console_inspect_project,
            project_build::device_console_build_project,
            project_build::device_console_cancel_build,
            project_build::device_console_install_build,
            service::device_console_acquire_control,
            service::device_console_release_control,
            service::device_console_control_status,
            service::device_console_invoke_command,
            service::device_console_pending_approvals,
            service::device_console_approve_request,
            service::device_console_deny_request,
            service::device_console_get_approval_enabled,
            service::device_console_set_approval_enabled,
            video_profile::device_console_get_video_profile,
            video_profile::device_console_set_video_profile,
            #[cfg(target_os = "windows")]
            media::device_console_embed_scrcpy,
            #[cfg(target_os = "windows")]
            media::device_console_stop_scrcpy,
            #[cfg(target_os = "windows")]
            video_surface::device_console_create_video_surface,
            #[cfg(target_os = "windows")]
            video_surface::device_console_resize_video_surface,
            #[cfg(target_os = "windows")]
            video_surface::device_console_destroy_video_surface,
            device_console_set_video_popup_covered,
            #[cfg(target_os = "windows")]
            video_surface::device_console_start_native_scrcpy,
            #[cfg(target_os = "windows")]
            video_surface::device_console_read_web_video,
            #[cfg(target_os = "windows")]
            video_surface::device_console_stop_native_scrcpy,
            #[cfg(target_os = "windows")]
            video_surface::device_console_native_touch,
            #[cfg(target_os = "windows")]
            video_surface::device_console_native_key,
            #[cfg(target_os = "windows")]
            video_surface::device_console_native_text,
            #[cfg(target_os = "windows")]
            video_surface::device_console_native_scroll,
            #[cfg(target_os = "windows")]
            video_surface::device_console_expand_panel,
            #[cfg(target_os = "windows")]
            video_surface::device_console_set_screen_power,
            #[cfg(target_os = "windows")]
            video_surface::device_console_rotate_device,
            #[cfg(target_os = "windows")]
            video_surface::device_console_get_clipboard,
            #[cfg(target_os = "windows")]
            video_surface::device_console_native_release_inputs,
            #[cfg(target_os = "windows")]
            video_surface::device_console_get_renderer_mode,
            #[cfg(target_os = "windows")]
            video_surface::device_console_get_renderer_preference,
            #[cfg(target_os = "windows")]
            video_surface::device_console_set_renderer_preference,
            #[cfg(target_os = "windows")]
            video_surface::device_console_report_drag,
            #[cfg(target_os = "windows")]
            video_surface::device_console_set_renderer_mode,
            #[cfg(target_os = "windows")]
            video_surface::device_console_set_compact_layout,
            #[cfg(target_os = "windows")]
            video_surface::device_console_get_fallback_reason
        ])
        .setup(|app| {
            service::start_mcp_status_emitter(app.handle().clone());
            // Start the loopback IPC server so MCP bridge can call read-only tools.
            // The JoinHandle is intentionally detached; the listener stops with the process.
            if let Err(error) = mcp_ipc::start_mcp_ipc(app.handle()) {
                eprintln!("mcp ipc server failed to start: {error}");
            }
            #[cfg(target_os = "windows")]
            video_surface::initialize_renderer_mode_from_env(&app.state::<video_surface::NativeSurfaceState>());
            #[cfg(target_os = "windows")]
            if std::env::var_os("DEVICE_CONSOLE_NATIVE_GATE_AUTORUN").is_some() {
                let serial = std::env::var("DEVICE_CONSOLE_NATIVE_SERIAL")
                    .unwrap_or_else(|_| "AN2FUT1B24002507".to_string());
                let server = std::env::var("DEVICE_CONSOLE_NATIVE_SERVER").unwrap_or_else(|_| {
                    "D:/Slate/evidence/local/scrcpy-v5.0.1/unpacked/scrcpy-win64-v5.0.1/scrcpy-server"
                        .to_string()
                });
                // Gate 需要覆盖原生 D3D11 路径：先按 DEVICE_CONSOLE_NATIVE_SURFACE_RECT
                // （"x,y,w,h"，主窗客户区坐标，缺省 420,60,360,760）建 owned popup
                // surface 并初始化 presenter，再启动流；否则 has_presenter=false
                // 会静默走 WebCodecs 回退，测不到原生渲染。
                if let Some(main_window) = app.get_webview_window("main") {
                    let rect = std::env::var("DEVICE_CONSOLE_NATIVE_SURFACE_RECT")
                        .unwrap_or_else(|_| "420,60,360,760".to_string());
                    let parts: Vec<i32> = rect
                        .split(',')
                        .filter_map(|part| part.trim().parse().ok())
                        .collect();
                    if parts.len() == 4 && parts[2] > 0 && parts[3] > 0 {
                        let surface = video_surface::device_console_create_video_surface(
                            main_window,
                            app.state(),
                            parts[0],
                            parts[1],
                            parts[2] as u32,
                            parts[3] as u32,
                        );
                        eprintln!("gate surface: {surface:?}");
                    }
                }
                let stream = video_surface::start_native_scrcpy_diagnostic(
                    app.handle().clone(),
                    app.state(),
                    serial,
                    server,
                )
                .map_err(|error| std::io::Error::new(std::io::ErrorKind::Other, error))?;
                eprintln!(
                    "auto native stream: scid={} port={}",
                    stream.scid, stream.port
                );

                if std::env::var_os("DEVICE_CONSOLE_NATIVE_INPUT_PROBE").is_some() {
                    let app_handle = app.handle().clone();
                    let request_id = Some(format!("diagnostic:{}", stream.scid));
                    std::thread::spawn(move || {
                        std::thread::sleep(std::time::Duration::from_secs(6));
                        let touch_probe =
                            std::env::var_os("DEVICE_CONSOLE_NATIVE_INPUT_PROBE_TOUCH").is_some();
                        let text_probe =
                            std::env::var_os("DEVICE_CONSOLE_NATIVE_INPUT_PROBE_TEXT").is_some();
                        let key_probe = std::env::var_os("DEVICE_CONSOLE_NATIVE_INPUT_PROBE_KEY")
                            .is_some()
                            || (!touch_probe && !text_probe);

                        if key_probe {
                            let keycode = std::env::var("DEVICE_CONSOLE_NATIVE_INPUT_PROBE_KEY")
                                .ok()
                                .and_then(|value| value.parse::<i32>().ok())
                                .unwrap_or(3);
                            let down = video_surface::native_key_blocking(
                                app_handle.state::<video_surface::NativeSurfaceState>(),
                                "down".to_string(),
                                keycode,
                                0,
                                request_id.clone(),
                            );
                            let up = video_surface::native_key_blocking(
                                app_handle.state::<video_surface::NativeSurfaceState>(),
                                "up".to_string(),
                                keycode,
                                0,
                                request_id.clone(),
                            );
                            eprintln!("input probe key={keycode} down={down:?} up={up:?}");
                        }

                        if touch_probe {
                            let points = [(850, 600), (650, 600), (450, 600), (250, 600)];
                            let mut results = Vec::new();
                            for (index, (x, y)) in points.iter().enumerate() {
                                let action = if index == 0 {
                                    "down"
                                } else if index + 1 == points.len() {
                                    "up"
                                } else {
                                    "move"
                                };
                                let result = video_surface::native_touch_blocking(
                                    app_handle.state::<video_surface::NativeSurfaceState>(),
                                    action.to_string(),
                                    *x,
                                    *y,
                                    0,
                                    request_id.clone(),
                                );
                                results.push(result);
                                std::thread::sleep(std::time::Duration::from_millis(60));
                            }
                            eprintln!("input probe touch swipe={results:?}");
                        }

                        if text_probe {
                            let text = std::env::var("DEVICE_CONSOLE_NATIVE_INPUT_PROBE_TEXT")
                                .unwrap_or_else(|_| "Slate input probe".to_string());
                            let result = video_surface::native_text_blocking(
                                app_handle.state::<video_surface::NativeSurfaceState>(),
                                text.clone(),
                                request_id,
                            );
                            eprintln!("input probe text={text:?} result={result:?}");
                        }
                    });
                }
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running Device Console");
}
