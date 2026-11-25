use std::process::Command;
#[cfg(windows)]
use std::os::windows::process::CommandExt;

use device_console_android::apps::parse_package_list;
use device_console_android::device_info::{
    parse_battery_level, parse_user_rotation, parse_wm_size,
};
use device_console_android::discovery::parse_adb_devices;
use serde::Serialize;

/// Windows 下隐藏 adb 子进程的控制台窗口（CREATE_NO_WINDOW），
/// 避免设备发现/信息读取每次调用都闪出黑色终端窗口并造成卡顿。
fn adb_command() -> Command {
    let mut command = Command::new("adb");
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    command
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceView {
    serial: String,
    state: String,
    usable: bool,
}

/// List Android devices via `adb devices` and parse the transport-level state
/// (`device` / `offline` / `unauthorized` / `recovery` / `sideload` /
/// `no permissions` / unknown). This is the Stage 03 replacement for the
/// demo device list; it is read-only and never mutates device state.
#[tauri::command]
pub fn device_console_list_devices() -> Result<Vec<DeviceView>, String> {
    let output = adb_command()
        .args(["devices"])
        .output()
        .map_err(|error| format!("failed to run adb: {error}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "adb devices exited with {}: {}",
            output.status,
            stderr.trim()
        ));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let devices = parse_adb_devices(&stdout);

    eprintln!(
        "device discovery: {} device(s) -> {}",
        devices.len(),
        devices
            .iter()
            .map(|device| format!("{}={}", device.serial(), device.state().label()))
            .collect::<Vec<_>>()
            .join(", ")
    );

    Ok(devices
        .into_iter()
        .map(|device| DeviceView {
            serial: device.serial().to_string(),
            state: device.state().label().to_string(),
            usable: device.state().is_usable(),
        })
        .collect())
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInfoView {
    model: Option<String>,
    api_level: Option<String>,
    release: Option<String>,
    abi: Option<String>,
    density: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    battery_level: Option<u8>,
    rotation: Option<String>,
}

fn adb_getprop(serial: &str, field: &str) -> Option<String> {
    // `adb shell getprop <key>` prints the raw value (e.g. `OCE-AN10`), not the
    // `[key]: [value]` bracket form produced by bare `getprop`. Read each
    // whitelisted key individually so no non-whitelisted property is fetched.
    // Some devices (e.g. HUAWEI OCE-AN10) reject `getprop` with multiple keys
    // ("Max 2 arguments"), so a single multi-key call is not portable anyway.
    let output = adb_command()
        .args(["-s", serial, "shell", "getprop", field])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let value = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if value.is_empty() {
        None
    } else {
        Some(value)
    }
}

/// Read a whitelisted set of device properties for the given serial and report
/// them, returning `None` for any field that is absent or unreadable rather
/// than guessing. Only `getprop` keys that are explicitly whitelisted are
/// requested; no other device data is read.
#[tauri::command]
pub fn device_console_device_info(serial: String) -> Result<DeviceInfoView, String> {
    let model = adb_getprop(&serial, "ro.product.model");
    let api_level = adb_getprop(&serial, "ro.build.version.sdk");
    let release = adb_getprop(&serial, "ro.build.version.release");
    let abi = adb_getprop(&serial, "ro.product.cpu.abi");
    let density = adb_getprop(&serial, "ro.sf.lcd_density");

    let wm_size = adb_command()
        .args(["-s", &serial, "shell", "wm", "size"])
        .output()
        .map_err(|error| format!("failed to run adb wm size: {error}"))?;

    let (width, height) = if wm_size.status.success() {
        match parse_wm_size(&String::from_utf8_lossy(&wm_size.stdout)) {
            Some((width, height)) => (Some(width), Some(height)),
            None => (None, None),
        }
    } else {
        (None, None)
    };

    let battery_level = adb_shell(&serial, &["dumpsys", "battery"])
        .and_then(|output| parse_battery_level(&output));
    let rotation = adb_shell(&serial, &["settings", "get", "system", "user_rotation"])
        .and_then(|output| parse_user_rotation(&output).map(str::to_string));

    eprintln!(
        "device info: serial={} model={:?} api={:?} release={:?} density={:?} size={:?}x{:?} battery={:?} rotation={:?}",
        serial, model, api_level, release, density, width, height, battery_level, rotation
    );

    Ok(DeviceInfoView {
        model,
        api_level,
        release,
        abi,
        density,
        width,
        height,
        battery_level,
        rotation,
    })
}

/// Run a whitelisted read-only `adb shell` command and return stdout on success.
fn adb_shell(serial: &str, args: &[&str]) -> Option<String> {
    let output = adb_command()
        .args(["-s", serial, "shell"])
        .args(args)
        .output()
        .ok()?;
    if output.status.success() {
        Some(String::from_utf8_lossy(&output.stdout).to_string())
    } else {
        None
    }
}

/// List third-party packages installed for the given serial using
/// `pm list packages -3`. Read-only; system packages are intentionally excluded
/// so the UI does not present hundreds of framework entries as user apps.
#[tauri::command]
pub fn device_console_list_apps(serial: String) -> Result<Vec<String>, String> {
    if serial.trim().is_empty() {
        return Err("serial must not be empty".to_string());
    }
    let output = adb_command()
        .args(["-s", &serial, "shell", "pm", "list", "packages", "-3"])
        .output()
        .map_err(|error| format!("failed to run adb pm list packages: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "pm list packages exited with {}: {}",
            output.status,
            stderr.trim()
        ));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let packages = parse_package_list(&stdout);
    eprintln!("device apps: serial={serial} packages={}", packages.len());
    Ok(packages)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_discovered_devices_to_views() {
        // parse_adb_devices is covered in the android crate; here we only
        // assert that the view projection keeps serial/state/usable intact.
        let devices = parse_adb_devices("List of devices attached\nserial-1\tdevice\nserial-2\tunauthorized\n");
        let views: Vec<DeviceView> = devices
            .into_iter()
            .map(|device| DeviceView {
                serial: device.serial().to_string(),
                state: device.state().label().to_string(),
                usable: device.state().is_usable(),
            })
            .collect();

        assert_eq!(views[0].serial, "serial-1");
        assert_eq!(views[0].state, "device");
        assert!(views[0].usable);

        assert_eq!(views[1].serial, "serial-2");
        assert_eq!(views[1].state, "unauthorized");
        assert!(!views[1].usable);
    }
}