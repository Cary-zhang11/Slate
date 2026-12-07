//! Windows AVD management through the official Android SDK CLI.
//!
//! Named AVD stop is limited to children tracked by this product. An explicit
//! stop-by-serial from the connected-device list is a separate operation.

use std::collections::{HashMap, HashSet};
use std::net::{Ipv4Addr, TcpListener};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use device_console_android::avd::parse_avd_list;
#[cfg(windows)]
use device_console_android::avd::parse_virtualization;
#[cfg(not(windows))]
use device_console_android::avd::VirtualizationState;
use device_console_android::discovery::{parse_adb_devices, DiscoveredDevice};
use serde::Serialize;

#[derive(Debug, Default)]
pub struct AvdState {
    owned: Mutex<HashMap<String, OwnedAvd>>,
    next_launch_id: AtomicU32,
}

#[derive(Debug, Clone, Copy)]
struct AvdLaunch {
    port: u16,
    id: u32,
}

#[derive(Debug)]
struct OwnedAvd {
    child: Child,
    launch: AvdLaunch,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AvdInfo {
    pub name: String,
    pub owned_by_us: bool,
    pub serial: Option<String>,
    pub launch_id: Option<u32>,
    pub ready: bool,
    pub external_count: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AvdStartResult {
    pub name: String,
    pub started: bool,
    pub reason: Option<String>,
    pub serial: Option<String>,
    pub launch_id: Option<u32>,
}

fn command_no_window(command: &mut Command) {
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
}

fn headless_args<'a>(name: &'a str, port: &'a str, skip_adb_auth: bool) -> Vec<&'a str> {
    let mut args = vec!["-avd", name, "-no-window", "-port", port];
    if skip_adb_auth {
        args.push("-skip-adb-auth");
    }
    args
}

fn supports_skip_adb_auth(emulator: &Path) -> bool {
    let mut command = Command::new(emulator);
    command
        .arg("-help-skip-adb-auth")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command_no_window(&mut command);
    let Ok(mut child) = command.spawn() else {
        return false;
    };
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

fn emulator_serial(port: u16) -> String {
    format!("emulator-{port}")
}

pub(crate) fn emulator_port(serial: &str) -> Option<u16> {
    let digits = serial.strip_prefix("emulator-")?;
    if digits.starts_with('0') || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

fn choose_console_port(occupied: &HashSet<u16>, available: impl Fn(u16) -> bool) -> Option<u16> {
    // Use even console ports within the conventional ADB local scan range.
    (5554..=5584)
        .step_by(2)
        .find(|port| !occupied.contains(port) && available(*port) && available(*port + 1))
}

fn prune_exited(owned: &mut HashMap<String, OwnedAvd>) {
    owned.retain(|_, instance| !matches!(instance.child.try_wait(), Ok(Some(_))));
}

/// A deadline on the small read-only probes keeps an unresponsive console from
/// backing up the discovery loop. Do not use adb wait-for-device.
fn adb_probe(args: &[&str], deadline: Instant) -> Result<String, String> {
    if Instant::now() >= deadline {
        return Err("ADB probe deadline exceeded".into());
    }
    let mut command = Command::new("adb");
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    command_no_window(&mut command);
    let mut child = command
        .spawn()
        .map_err(|error| format!("failed to run adb: {error}"))?;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => {
                let output = child
                    .wait_with_output()
                    .map_err(|error| format!("read adb output: {error}"))?;
                return if output.status.success() {
                    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
                } else {
                    Err(format!(
                        "adb {} exited with {}",
                        args.join(" "),
                        output.status
                    ))
                };
            }
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            result => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(match result {
                    Err(error) => format!("wait for adb: {error}"),
                    _ => format!("adb {} timed out", args.join(" ")),
                });
            }
        }
    }
}

fn adb_devices(deadline: Instant) -> Result<Vec<DiscoveredDevice>, String> {
    adb_probe(&["devices"], deadline).map(|stdout| parse_adb_devices(&stdout))
}

fn parse_console_avd_name(stdout: &str) -> Option<&str> {
    let mut lines = stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    let name = lines.next()?;
    (validate_avd_name(name).is_ok() && lines.next() == Some("OK") && lines.next().is_none())
        .then_some(name)
}

#[derive(Debug)]
struct ObservedAvd {
    name: String,
    port: u16,
    ready: bool,
}

fn observe_emulators(
    devices: &[DiscoveredDevice],
    check_boot: bool,
    deadline: Instant,
) -> Vec<ObservedAvd> {
    devices
        .iter()
        .filter_map(|device| {
            let serial = device.serial();
            let port = emulator_port(serial)?;
            let probe_deadline = || deadline.min(Instant::now() + Duration::from_millis(750));
            let response =
                adb_probe(&["-s", serial, "emu", "avd", "name"], probe_deadline()).ok()?;
            let name = parse_console_avd_name(&response)?.to_string();
            let ready = check_boot
                && device.state().is_usable()
                && adb_probe(
                    &["-s", serial, "shell", "getprop", "sys.boot_completed"],
                    probe_deadline(),
                )
                .is_ok_and(|value| value.trim() == "1");
            Some(ObservedAvd { name, port, ready })
        })
        .collect()
}

fn owned_ready(name: &str, port: u16, observed: &[ObservedAvd]) -> bool {
    observed
        .iter()
        .any(|item| item.port == port && item.name == name && item.ready)
}

fn avd_info(name: String, launch: Option<AvdLaunch>, observed: &[ObservedAvd]) -> AvdInfo {
    if let Some(launch) = launch {
        return AvdInfo {
            ready: owned_ready(&name, launch.port, observed),
            name,
            owned_by_us: true,
            serial: Some(emulator_serial(launch.port)),
            launch_id: Some(launch.id),
            external_count: 0,
        };
    }
    let mut external = observed.iter().filter(|item| item.name == name);
    let first = external.next();
    let external_count = usize::from(first.is_some()) + external.count();
    let unique = first.filter(|_| external_count == 1);
    AvdInfo {
        name,
        owned_by_us: false,
        serial: unique.map(|item| emulator_serial(item.port)),
        launch_id: None,
        ready: unique.is_some_and(|item| item.ready),
        external_count,
    }
}

/// 轮询 `adb devices` 直到指定序列号消失（或超时）。返回是否已消失。
fn wait_emulator_gone(serial: &str, timeout: std::time::Duration) -> bool {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        let mut command = Command::new("adb");
        command.arg("devices");
        command_no_window(&mut command);
        let gone = match command.output() {
            Ok(output) if output.status.success() => {
                let stdout = String::from_utf8_lossy(&output.stdout);
                !stdout
                    .lines()
                    .skip(1)
                    .filter_map(|line| line.split_whitespace().next())
                    .any(|candidate| candidate == serial)
            }
            // adb 自己出错时不要把"没查到"误判成"已退出"。
            _ => false,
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

/// List definitions plus observed emulator identity and Android boot readiness.
#[tauri::command(async)]
pub fn device_console_list_avds(state: tauri::State<'_, AvdState>) -> Result<Vec<AvdInfo>, String> {
    let mut command = Command::new(emulator_path()?);
    command_no_window(&mut command);
    let output = command
        .arg("-list-avds")
        .output()
        .map_err(|e| format!("failed to list AVDs: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("emulator -list-avds failed: {}", stderr.trim()));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let names = parse_avd_list(&stdout);
    let owned_before_probe: HashMap<_, _> = {
        let mut owned = state
            .owned
            .lock()
            .map_err(|_| "avd state poisoned".to_string())?;
        prune_exited(&mut owned);
        owned
            .iter()
            .map(|(name, instance)| (name.clone(), instance.launch))
            .collect()
    };
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut devices = adb_devices(deadline).unwrap_or_default();
    // An unrelated slow console must not block the usual Slate launch case.
    let owned_ports: HashSet<_> = owned_before_probe
        .values()
        .map(|launch| launch.port)
        .collect();
    devices.sort_by_key(|device| {
        !emulator_port(device.serial()).is_some_and(|port| owned_ports.contains(&port))
    });
    let observed = observe_emulators(&devices, true, deadline);
    let mut owned = state
        .owned
        .lock()
        .map_err(|_| "avd state poisoned".to_string())?;
    prune_exited(&mut owned);
    Ok(names
        .into_iter()
        .map(|name| {
            let launch = owned.get(&name).map(|instance| instance.launch);
            // Do not use a readiness observation taken across a concurrent launch.
            let matching_observations = match launch {
                Some(launch)
                    if owned_before_probe.get(&name).map(|previous| previous.id)
                        != Some(launch.id) =>
                {
                    &[][..]
                }
                _ => &observed,
            };
            avd_info(name, launch, matching_observations)
        })
        .collect())
}

/// Start an AVD. The child process is tracked so only this instance can be
/// stopped later; no existing emulator is touched.
#[tauri::command(async)]
pub fn device_console_start_avd(
    state: tauri::State<'_, AvdState>,
    name: String,
) -> Result<AvdStartResult, String> {
    validate_avd_name(&name)?;
    let emulator = emulator_path()?;
    // Probe before taking the launch lock. Older SDKs keep their normal auth
    // flow rather than rejecting an unknown option at startup.
    let skip_adb_auth = supports_skip_adb_auth(&emulator);
    let deadline = Instant::now() + Duration::from_secs(3);
    // Start ADB discovery before the emulator claims its explicit port.
    let devices = adb_devices(deadline)?;
    let observed = observe_emulators(&devices, false, deadline);
    // Serialize the check, port choice and spawn (including starts from MCP).
    let mut owned = state
        .owned
        .lock()
        .map_err(|_| "avd state poisoned".to_string())?;
    prune_exited(&mut owned);
    if let Some(instance) = owned.get(&name) {
        return Ok(AvdStartResult {
            name,
            started: true,
            reason: Some("already started by this app".into()),
            serial: Some(emulator_serial(instance.launch.port)),
            launch_id: Some(instance.launch.id),
        });
    }
    if observed.iter().any(|item| item.name == name) {
        return Ok(AvdStartResult {
            name,
            started: false,
            reason: Some("该 AVD 已在 Slate 外部运行；请选择已连接的实例，不会接管其窗口".into()),
            serial: None,
            launch_id: None,
        });
    }
    let occupied: HashSet<_> = devices
        .iter()
        .filter_map(|device| emulator_port(device.serial()))
        .chain(owned.values().map(|instance| instance.launch.port))
        .collect();
    let port = choose_console_port(&occupied, |port| {
        TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok()
    })
    .ok_or("no free emulator console/ADB port pair in 5554–5585")?;
    let mut command = Command::new(emulator);
    command
        .args(headless_args(&name, &port.to_string(), skip_adb_auth))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command_no_window(&mut command);
    let child = command
        .spawn()
        .map_err(|e| format!("failed to start AVD: {e}"))?;
    let id = state.next_launch_id.fetch_add(1, Ordering::Relaxed);
    owned.insert(
        name.clone(),
        OwnedAvd {
            child,
            launch: AvdLaunch { port, id },
        },
    );
    Ok(AvdStartResult {
        name,
        started: true,
        reason: None,
        serial: Some(emulator_serial(port)),
        launch_id: Some(id),
    })
}

/// Stop a tracked AVD through its verified console, not by killing the SDK
/// launcher process (which can leave its QEMU child behind on Windows).
#[tauri::command(async)]
pub fn device_console_stop_avd(
    state: tauri::State<'_, AvdState>,
    name: String,
) -> Result<bool, String> {
    validate_avd_name(&name)?;
    let launch_id = {
        let mut owned = state
            .owned
            .lock()
            .map_err(|_| "avd state poisoned".to_string())?;
        let instance = owned
            .get_mut(&name)
            .ok_or("AVD was not started by this app; refusing to stop it")?;
        if child_exited(&mut instance.child)? {
            owned.remove(&name);
            return Ok(true);
        }
        let serial = emulator_serial(instance.launch.port);
        let response = adb_probe(
            &["-s", &serial, "emu", "avd", "name"],
            Instant::now() + Duration::from_secs(1),
        );
        if child_exited(&mut instance.child)? {
            owned.remove(&name);
            return Ok(true);
        }
        if response.as_deref().ok().and_then(parse_console_avd_name) != Some(name.as_str()) {
            return Err(format!(
                "cannot verify {name} on {serial}; its emulator console may still be starting"
            ));
        }
        adb_probe(
            &["-s", &serial, "emu", "kill"],
            Instant::now() + Duration::from_secs(2),
        )?;
        instance.launch.id
    };

    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let mut owned = state
            .owned
            .lock()
            .map_err(|_| "avd state poisoned".to_string())?;
        let Some(instance) = owned
            .get_mut(&name)
            .filter(|instance| instance.launch.id == launch_id)
        else {
            return Ok(true); // Already reaped, possibly by a concurrent list.
        };
        if child_exited(&mut instance.child)? {
            owned.remove(&name);
            return Ok(true);
        }
        drop(owned);
        if Instant::now() >= deadline {
            return Err(format!("emulator {name} did not exit within 30s"));
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn child_exited(child: &mut Child) -> Result<bool, String> {
    child
        .try_wait()
        .map(|status| status.is_some())
        .map_err(|error| format!("check emulator launcher: {error}"))
}

/// 关闭一个**任意来源**的模拟器实例（本产品的、Android Studio 的、命令行的）。
///
/// 与 `device_console_stop_avd` 不同，这个操作按用户在「已连接设备」列表
/// 明确选择的序列号关闭实例，不要求 Slate 持有该实例；不会在启动时自动调用。
#[tauri::command]
pub async fn device_console_stop_emulator(
    state: tauri::State<'_, AvdState>,
    serial: String,
) -> Result<bool, String> {
    let serial = serial.trim().to_string();
    // 只接受 emulator-<port>：真机没有「关闭」语义（adb 关不掉手机），
    // 白名单式字符校验同时挡掉把奇怪参数塞进 adb 命令行的可能。
    if emulator_port(&serial).is_none() {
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
        prune_exited(&mut owned);
    }
    Ok(true)
}

#[cfg(test)]
#[path = "avd_embedded_offline_tests.rs"]
mod avd_embedded_offline_tests;

fn avdmanager_path() -> Result<PathBuf, String> {
    let path = sdk_root()?
        .join("cmdline-tools")
        .join("latest")
        .join("bin")
        .join(if cfg!(windows) {
            "avdmanager.bat"
        } else {
            "avdmanager"
        });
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
