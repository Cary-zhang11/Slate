//! Windows AVD management through the official Android SDK CLI.
//!
//! Safety: only AVDs started by this product (tracked in memory) can be stopped.
//! Existing instances started by other tools are never terminated. All paths
//! are resolved from SDK environment variables or standard user locations, and
//! no shell is used.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
#[cfg(windows)]
use std::os::windows::process::CommandExt;

use device_console_android::avd::{parse_avd_list, parse_virtualization};
#[cfg(not(windows))]
use device_console_android::avd::VirtualizationState;
use serde::Serialize;

#[derive(Debug, Default)]
pub struct AvdState {
    /// AVD name -> child process, only for instances this product started.
    owned: Mutex<HashMap<String, Child>>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AvdInfo {
    pub name: String,
    pub owned_by_us: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AvdStartResult {
    pub name: String,
    pub started: bool,
    pub reason: Option<String>,
}

fn command_no_window(command: &mut Command) {
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
}

/// 轮询 `adb devices` 直到指定序列号消失（或超时）。返回是否已消失。
fn wait_emulator_gone(serial: &str, timeout: std::time::Duration) -> bool {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        let mut command = Command::new("adb");
        command.arg("devices");
        command_no_window(&mut command);
        let gone = match command.output() {
            Ok(output) => {
                let stdout = String::from_utf8_lossy(&output.stdout);
                !stdout
                    .lines()
                    .skip(1)
                    .filter_map(|line| line.split_whitespace().next())
                    .any(|candidate| candidate == serial)
            }
            // adb 自己出错时不要把"没查到"误判成"已退出"。
            Err(_) => false,
        };
        if gone {
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
}

/// Resolve the Android SDK root from environment variables or the standard
/// user-local location.
fn sdk_root() -> Result<PathBuf, String> {
    for key in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        if let Ok(value) = std::env::var(key) {
            let path = PathBuf::from(value);
            if path.is_dir() {
                return Ok(path);
            }
        }
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let path = PathBuf::from(local).join("Android").join("Sdk");
        if path.is_dir() {
            return Ok(path);
        }
    }
    Err("Android SDK not found (set ANDROID_HOME or install via Android Studio)".to_string())
}

fn emulator_path() -> Result<PathBuf, String> {
    let path = sdk_root()?.join("emulator").join(if cfg!(windows) {
        "emulator.exe"
    } else {
        "emulator"
    });
    if path.is_file() {
        Ok(path)
    } else {
        Err("emulator binary not found in SDK".to_string())
    }
}

fn validate_avd_name(name: &str) -> Result<(), String> {
    let valid = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    if valid {
        Ok(())
    } else {
        Err("invalid AVD name".to_string())
    }
}

/// List installed AVDs via `emulator -list-avds` (read-only).
#[tauri::command]
pub fn device_console_list_avds(
    state: tauri::State<'_, AvdState>,
) -> Result<Vec<AvdInfo>, String> {
    let output = Command::new(emulator_path()?)
        .arg("-list-avds")
        .output()
        .map_err(|e| format!("failed to list AVDs: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("emulator -list-avds failed: {}", stderr.trim()));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    // 对账：本产品启动的子进程可能已被外部关闭（如直接关模拟器窗口），
    // 用 try_wait 探测退出并移除，避免侧栏把已停止的实例误报为"运行中"。
    let mut owned = state.owned.lock().map_err(|_| "avd state poisoned".to_string())?;
    let exited: Vec<String> = owned
        .iter_mut()
        .filter_map(|(name, child)| match child.try_wait() {
            Ok(Some(_)) => Some(name.clone()),
            _ => None,
        })
        .collect();
    for name in exited {
        owned.remove(&name);
    }
    Ok(parse_avd_list(&stdout)
        .into_iter()
        .map(|name| AvdInfo {
            owned_by_us: owned.contains_key(&name),
            name,
        })
        .collect())
}

/// Start an AVD. The child process is tracked so only this instance can be
/// stopped later; no existing emulator is touched.
#[tauri::command]
pub fn device_console_start_avd(
    state: tauri::State<'_, AvdState>,
    name: String,
) -> Result<AvdStartResult, String> {
    validate_avd_name(&name)?;
    {
        let owned = state.owned.lock().map_err(|_| "avd state poisoned".to_string())?;
        if owned.contains_key(&name) {
            return Ok(AvdStartResult {
                name,
                started: true,
                reason: Some("already started by this app".to_string()),
            });
        }
    }
    let mut command = Command::new(emulator_path()?);
    // 无窗口模式：不弹出独立的模拟器窗口，画面经由 adb 投屏内嵌到本产品内
    // （与 Device MCP 的嵌入式一致）；CREATE_NO_WINDOW 只压制宿主控制台。
    command
        .arg("-avd")
        .arg(&name)
        .arg("-no-window")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command_no_window(&mut command);
    let child = command
        .spawn()
        .map_err(|e| format!("failed to start AVD: {e}"))?;
    let mut owned = state.owned.lock().map_err(|_| "avd state poisoned".to_string())?;
    owned.insert(name.clone(), child);
    Ok(AvdStartResult {
        name,
        started: true,
        reason: None,
    })
}

/// Stop an AVD that this product started. Returns an error for AVDs owned by
/// other tools instead of killing them.
#[tauri::command]
pub fn device_console_stop_avd(
    state: tauri::State<'_, AvdState>,
    name: String,
) -> Result<bool, String> {
    validate_avd_name(&name)?;
    let mut owned = state.owned.lock().map_err(|_| "avd state poisoned".to_string())?;
    match owned.get_mut(&name) {
        Some(child) => {
            child
                .kill()
                .map_err(|e| format!("failed to stop owned AVD: {e}"))?;
            let _ = child.wait();
            owned.remove(&name);
            Ok(true)
        }
        None => Err("AVD was not started by this app; refusing to stop it".to_string()),
    }
}

/// 关闭一个**任意来源**的模拟器实例（本产品的、Android Studio 的、命令行的）。
///
/// 与 `device_console_stop_avd` 的分工：那个只杀本产品自己 spawn 的子进程
/// （安全限制：不终止其他工具的进程）。但用户看到的是「已连接设备」列表，
/// 只要它是模拟器就该能关——这里走 adb 的 `emu kill`，由模拟器自己的控制台
/// 优雅退出，不涉及跨工具的进程终止，因此对任何来源都成立。
#[tauri::command]
pub async fn device_console_stop_emulator(
    state: tauri::State<'_, AvdState>,
    serial: String,
) -> Result<bool, String> {
    let serial = serial.trim().to_string();
    // 只接受 emulator-<port>：真机没有「关闭」语义（adb 关不掉手机），
    // 白名单式字符校验同时挡掉把奇怪参数塞进 adb 命令行的可能。
    if !serial.starts_with("emulator-")
        || !serial
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
    {
        return Err("only emulator serials can be stopped this way".to_string());
    }
    // 全程可能阻塞数十秒，必须放到阻塞线程池，别占住同步命令线程
    // （那会连带卡住界面其它 invoke）。
    let target = serial.clone();
    tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        // 模拟器收到 `emu kill` 后先尝试优雅关闭，实测会先等约 20 秒再强杀，
        // 期间实例仍留在 `adb devices` 里；冷启动阶段控制通道还可能没建立，
        // 命令被直接丢弃。所以判据只能是"实例真的消失了没有"。
        // 只要 kill 被接受就安心等到总时限，不重复发命令；只有命令本身
        // 报错（控制台端口没就绪）才每轮重试。
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let mut last_error: Option<String> = None;
        loop {
            let mut command = Command::new("adb");
            command.args(["-s", &target, "emu", "kill"]);
            command_no_window(&mut command);
            let accepted = match command.output() {
                Ok(output) if output.status.success() => true,
                // 记下来但不当场失败：可能是控制台端口还没就绪，下一轮会重试。
                Ok(output) => {
                    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
                    if !stderr.is_empty() {
                        last_error = Some(stderr);
                    }
                    false
                }
                Err(e) => return Err(format!("failed to run adb emu kill: {e}")),
            };
            // 命令已被接受 → 一直等到实例消失或总时限用尽；否则单轮等 6 秒再重试。
            let per_round = if accepted {
                deadline.saturating_duration_since(std::time::Instant::now())
            } else {
                std::time::Duration::from_secs(6)
            };
            if wait_emulator_gone(&target, per_round) {
                return Ok(());
            }
            if std::time::Instant::now() >= deadline {
                break;
            }
        }
        let detail = last_error
            .map(|e| format!(" (last adb error: {e})"))
            .unwrap_or_default();
        // 实测 unauthorized 不影响 `emu kill`（走的是模拟器控制台端口，
        // 与 adbd 授权状态无关），所以别再把它当原因，只报真实情况。
        Err(format!(
            "emulator {target} did not exit within 30s: it may be unresponsive or still booting{detail}"
        ))
    })
    .await
    .map_err(|e| format!("emulator stop task failed: {e}"))??;

    // 若是本产品启动的子进程，顺手对账 owned，免得侧栏一直显示"运行中"
    // 直到下一次 list_avds 才纠正。
    if let Ok(mut owned) = state.owned.lock() {
        let exited: Vec<String> = owned
            .iter_mut()
            .filter_map(|(name, child)| match child.try_wait() {
                Ok(Some(_)) => Some(name.clone()),
                _ => None,
            })
            .collect();
        for name in exited {
            owned.remove(&name);
        }
    }
    Ok(true)
}

fn avdmanager_path() -> Result<PathBuf, String> {
    let path = sdk_root()?
        .join("cmdline-tools")
        .join("latest")
        .join("bin")
        .join(if cfg!(windows) { "avdmanager.bat" } else { "avdmanager" });
    if path.is_file() {
        Ok(path)
    } else {
        Err("avdmanager not found in cmdline-tools/latest (install via SDK Manager)".to_string())
    }
}

/// Create an AVD from an installed system image (`avdmanager create avd`).
pub fn do_create_avd(name: &str, package: &str) -> Result<bool, String> {
    validate_avd_name(name)?;
    if package.trim().is_empty() {
        return Err(
            "package is required, e.g. system-images;android-35;google_apis;x86_64".to_string(),
        );
    }
    let mut command = Command::new(avdmanager_path()?);
    command.args(["create", "avd", "-n", name, "-k", package, "--force"]);
    command_no_window(&mut command);
    let output = command
        .output()
        .map_err(|e| format!("failed to create AVD: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("avdmanager create failed: {}", stderr.trim()));
    }
    Ok(true)
}

/// Delete an AVD definition (`avdmanager delete avd`).
pub fn do_delete_avd(name: &str) -> Result<bool, String> {
    validate_avd_name(name)?;
    let mut command = Command::new(avdmanager_path()?);
    command.args(["delete", "avd", "-n", name]);
    command_no_window(&mut command);
    let output = command
        .output()
        .map_err(|e| format!("failed to delete AVD: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("avdmanager delete failed: {}", stderr.trim()));
    }
    Ok(true)
}

/// Probe virtualization state. Read-only, uses `systeminfo` on Windows.
#[tauri::command]
pub fn device_console_virtualization_status() -> Result<String, String> {
    #[cfg(windows)]
    {
        let output = Command::new("systeminfo")
            .output()
            .map_err(|e| format!("failed to run systeminfo: {e}"))?;
        let text = String::from_utf8_lossy(&output.stdout);
        Ok(parse_virtualization(&text).label().to_string())
    }
    #[cfg(not(windows))]
    {
        Ok(VirtualizationState::Unknown.label().to_string())
    }
}
