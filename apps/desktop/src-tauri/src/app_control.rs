use std::process::Command;
#[cfg(windows)]
use std::os::windows::process::CommandExt;

use device_console_android::launcher::parse_resolve_activity;
use serde::Serialize;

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
#[tauri::command]
pub fn device_console_resolve_app(
    serial: String,
    package: String,
) -> Result<LaunchTargetView, String> {
    validate_serial(&serial)?;
    validate_package(&package)?;
    let output = adb_command()
        .args([
            "-s",
            &serial,
            "shell",
            "cmd",
            "package",
            "resolve-activity",
            "--brief",
            &package,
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
        package,
        component,
        launchable,
        reason,
    })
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

    let resolved = device_console_resolve_app(serial.clone(), package.clone())?;
    let component = resolved
        .component
        .ok_or_else(|| "package has no launchable activity".to_string())?;
    let output = adb_command()
        .args(["-s", &serial, "shell", "am", "start", "-n", &component])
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
    let output = adb_command()
        .args(["-s", &serial, "shell", "am", "force-stop", &package])
        .output()
        .map_err(|error| format!("failed to stop app: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("am force-stop failed: {}", stderr.trim()));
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
