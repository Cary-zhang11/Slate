use std::process::Command;
#[cfg(windows)]
use std::os::windows::process::CommandExt;

use device_console_android::apps::{parse_package_op_output, PackageOpResult};
use device_console_android::launcher::parse_resolve_activity;
use serde::Serialize;

use crate::service::CommandServiceState;

fn adb_command() -> Command {
    let mut command = Command::new("adb");
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    command
}

fn validate_serial(serial: &str) -> Result<(), String> {
    if serial.trim().is_empty() {
        return Err("serial must not be empty".to_string());
    }
    Ok(())
}

fn validate_package(package: &str) -> Result<(), String> {
    let valid = !package.is_empty()
        && package
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_')
            && package.split('.').all(|segment| !segment.is_empty());
    if valid {
        Ok(())
    } else {
        Err("invalid package name".to_string())
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchTargetView {
    pub package: String,
    pub component: Option<String>,
    pub launchable: bool,
    pub reason: Option<String>,
}

/// Resolve the launcher activity for a package. Read-only, so it does not
/// require a lease. `launchable=false` is returned rather than an error when
/// the package has no default launcher activity.
pub fn do_resolve_app(serial: &str, package: &str) -> Result<LaunchTargetView, String> {
    validate_serial(serial)?;
    validate_package(package)?;
    let output = adb_command()
        .args([
            "-s",
            serial,
            "shell",
            "cmd",
            "package",
            "resolve-activity",
            "--brief",
            package,
        ])
        .output()
        .map_err(|error| format!("failed to resolve activity: {error}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let component = parse_resolve_activity(&stdout);
    let launchable = component.is_some();
    let reason = if launchable {
        None
    } else {
        Some("no launchable activity".to_string())
    };
    Ok(LaunchTargetView {
        package: package.to_string(),
        component,
        launchable,
        reason,
    })
}

#[tauri::command]
pub fn device_console_resolve_app(
    serial: String,
    package: String,
) -> Result<LaunchTargetView, String> {
    do_resolve_app(&serial, &package)
}

/// Launch a package by its resolved component (no lease; callers gate access).
pub fn do_launch_app(serial: &str, package: &str) -> Result<bool, String> {
    validate_serial(serial)?;
    validate_package(package)?;
    let resolved = do_resolve_app(serial, package)?;
    let component = resolved
        .component
        .ok_or_else(|| "package has no launchable activity".to_string())?;
    let output = adb_command()
        .args(["-s", serial, "shell", "am", "start", "-n", &component])
        .output()
        .map_err(|error| format!("failed to launch app: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("am start failed: {}", stderr.trim()));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    if stdout.to_ascii_lowercase().contains("error") {
        return Err(format!("am start reported error: {}", stdout.trim()));
    }
    Ok(true)
}

/// Launch a package by its resolved component. Requires a live control lease.
#[tauri::command]
pub fn device_console_launch_app(
    serial: String,
    package: String,
    lease: tauri::State<'_, crate::service::CommandServiceState>,
) -> Result<bool, String> {
    validate_serial(&serial)?;
    validate_package(&package)?;
    lease.require_write("device.app.launch")?;
    do_launch_app(&serial, &package)
}

/// Force-stop a package (no lease; callers gate access).
pub fn do_stop_app(serial: &str, package: &str) -> Result<bool, String> {
    validate_serial(serial)?;
    validate_package(package)?;
    let output = adb_command()
        .args(["-s", serial, "shell", "am", "force-stop", package])
        .output()
        .map_err(|error| format!("failed to stop app: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("am force-stop failed: {}", stderr.trim()));
    }
    Ok(true)
}

/// Force-stop a package. Requires a live control lease.
#[tauri::command]
pub fn device_console_stop_app(
    serial: String,
    package: String,
    lease: tauri::State<'_, crate::service::CommandServiceState>,
) -> Result<bool, String> {
    validate_serial(&serial)?;
    validate_package(&package)?;
    lease.require_write("device.app.stop")?;
    do_stop_app(&serial, &package)
}

/// Validate a host-side APK path for install. Only absolute paths ending in
/// `.apk` that exist as a file are accepted; no shell is used so metacharacters
/// cannot inject additional arguments.
fn validate_apk_path(path: &str) -> Result<(), String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("apk path must not be empty".to_string());
    }
    let candidate = std::path::Path::new(trimmed);
    if !candidate.is_absolute() {
        return Err("apk path must be absolute".to_string());
    }
    if candidate.extension().and_then(|e| e.to_str()) != Some("apk") {
        return Err("apk path must end in .apk".to_string());
    }
    if !candidate.is_file() {
        return Err("apk file does not exist".to_string());
    }
    Ok(())
}

/// Install an APK from the host onto the device (no lease; callers gate access).
pub fn do_install_app(serial: &str, apk_path: &str) -> Result<bool, String> {
    validate_serial(serial)?;
    validate_apk_path(apk_path)?;
    let output = adb_command()
        .args(["-s", serial, "install", "-r", apk_path])
        .output()
        .map_err(|error| format!("failed to run pm install: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("adb install exit: {}", stderr.trim()).chars().take(64).collect());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    match parse_package_op_output(&stdout) {
        PackageOpResult::Success => Ok(true),
        PackageOpResult::Failure(reason) => Err(reason),
    }
}

/// Install an APK from the host onto the device. Requires a live control lease
/// (mutating, registered as device.app.install). Returns a structured result
/// so failure reason codes reach the UI rather than being guessed.
#[tauri::command]
pub fn device_console_install_app(
    serial: String,
    apk_path: String,
    lease: tauri::State<'_, CommandServiceState>,
) -> Result<bool, String> {
    lease.require_write("device.app.install")?;
    do_install_app(&serial, &apk_path)
}

/// Uninstall a package (no lease; callers gate access).
pub fn do_uninstall_app(serial: &str, package: &str) -> Result<bool, String> {
    validate_serial(serial)?;
    validate_package(package)?;
    let output = adb_command()
        .args(["-s", serial, "uninstall", package])
        .output()
        .map_err(|error| format!("failed to run pm uninstall: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("adb uninstall exit: {}", stderr.trim()).chars().take(64).collect());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    match parse_package_op_output(&stdout) {
        PackageOpResult::Success => Ok(true),
        PackageOpResult::Failure(reason) => Err(reason),
    }
}

/// Uninstall a package. Destructive operation requiring a live control lease
/// and an explicit registered command (device.app.uninstall), separate from
/// launch/stop so it cannot be triggered by a broad write grant alone.
#[tauri::command]
pub fn device_console_uninstall_app(
    serial: String,
    package: String,
    lease: tauri::State<'_, CommandServiceState>,
) -> Result<bool, String> {
    lease.require_write("device.app.uninstall")?;
    do_uninstall_app(&serial, &package)
}

/// Open a URL. Only http/https are accepted so a hostile call cannot reach an
/// arbitrary intent (file://, tel:, raw am). `am start` args are passed as argv
/// (no shell), so metacharacters cannot inject further arguments.
pub fn do_open_url(serial: &str, url: &str) -> Result<bool, String> {
    validate_serial(serial)?;
    let trimmed = url.trim();
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return Err("url must start with http:// or https://".to_string());
    }
    let output = adb_command()
        .args([
            "-s", serial, "shell", "am", "start", "-a",
            "android.intent.action.VIEW", "-d", trimmed,
        ])
        .output()
        .map_err(|error| format!("failed to open url: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("am start failed: {}", stderr.trim()));
    }
    Ok(true)
}

/// Open the main Settings activity.
pub fn do_open_settings(serial: &str) -> Result<bool, String> {
    validate_serial(serial)?;
    let output = adb_command()
        .args([
            "-s", serial, "shell", "am", "start",
            "-a", "android.settings.SETTINGS",
        ])
        .output()
        .map_err(|error| format!("failed to open settings: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("am start failed: {}", stderr.trim()));
    }
    Ok(true)
}

/// Write a settings value. `namespace` is restricted to the three real Settings
/// providers (system/secure/global); `settings put` is invoked via argv.
pub fn do_set_setting(serial: &str, namespace: &str, key: &str, value: &str) -> Result<bool, String> {
    validate_serial(serial)?;
    if !matches!(namespace, "system" | "secure" | "global") {
        return Err("namespace must be system, secure, or global".to_string());
    }
    if key.trim().is_empty() || value.is_empty() {
        return Err("key and value must not be empty".to_string());
    }
    let output = adb_command()
        .args(["-s", serial, "shell", "settings", "put", namespace, key, value])
        .output()
        .map_err(|error| format!("failed to set setting: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("settings put failed: {}", stderr.trim()));
    }
    Ok(true)
}

/// Toggle dark mode via `cmd uimode night`.
pub fn do_set_appearance(serial: &str, dark: bool) -> Result<bool, String> {
    validate_serial(serial)?;
    let mode = if dark { "yes" } else { "no" };
    let output = adb_command()
        .args(["-s", serial, "shell", "cmd", "uimode", "night", mode])
        .output()
        .map_err(|error| format!("failed to set appearance: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("cmd uimode failed: {}", stderr.trim()));
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_package_names() {
        assert!(validate_package("com.tencent.wework").is_ok());
        assert!(validate_package("bad..name").is_err());
        assert!(validate_package("com.bad name").is_err());
        assert!(validate_package("").is_err());
    }

    #[test]
    fn validate_serial_rejects_blank() {
        assert!(validate_serial(" ").is_err());
        assert!(validate_serial("AN2FUT1B24002507").is_ok());
    }
}
