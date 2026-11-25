use std::process::Command;
#[cfg(windows)]
use std::os::windows::process::CommandExt;

use device_console_android::apps::{parse_package_op_output, PackageOpResult};
use device_console_android::launcher::parse_resolve_activity;
use serde::Serialize;

use crate::service::CommandServiceState;

pub(crate) fn adb_command() -> Command {
    let mut command = Command::new("adb");
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    command
}

pub(crate) fn validate_serial(serial: &str) -> Result<(), String> {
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

// ---------------------------------------------------------------------------
// Read-only probes, device management and UI-element tools for MCP IPC.
// Everything below shells out to adb with argv (no local shell); only the
// device-side script strings are interpreted by the device's own sh.
// ---------------------------------------------------------------------------

pub(crate) fn adb_shell(serial: &str, script: &str) -> Result<String, String> {
    validate_serial(serial)?;
    let output = adb_command()
        .args(["-s", serial, "shell", script])
        .output()
        .map_err(|error| format!("adb shell failed: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("adb shell failed: {}", stderr.trim()));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Focused window / app of the device.
pub fn do_foreground_app(serial: &str) -> Result<String, String> {
    let focused = adb_shell(
        serial,
        "dumpsys window | grep -E 'mCurrentFocus|mFocusedApp' | head -n 2",
    )?;
    if focused.is_empty() {
        return Err("device reported no focused window".to_string());
    }
    Ok(focused)
}

/// Recent entries of the logcat crash buffer.
pub fn do_crash_reports(serial: &str) -> Result<String, String> {
    adb_shell(serial, "logcat -b crash -d -t 120")
}

/// Read one Settings provider value (`settings get`).
pub fn do_get_setting(serial: &str, namespace: &str, key: &str) -> Result<String, String> {
    validate_serial(serial)?;
    if !matches!(namespace, "system" | "secure" | "global") {
        return Err("namespace must be system, secure, or global".to_string());
    }
    if key.trim().is_empty() {
        return Err("key must not be empty".to_string());
    }
    let output = adb_command()
        .args(["-s", serial, "shell", "settings", "get", namespace, key])
        .output()
        .map_err(|error| format!("settings get failed: {error}"))?;
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Last known location parsed from `dumpsys location`.
pub fn do_location(serial: &str) -> Result<serde_json::Value, String> {
    let dump = adb_shell(
        serial,
        "dumpsys location | grep -E 'Location\\[' | head -n 6",
    )?;
    let mut provider: Option<String> = None;
    let mut lat: Option<f64> = None;
    let mut lng: Option<f64> = None;
    for line in dump.lines() {
        // Lines look like: `Location[gps 39.904200,116.407400 hAcc=... ]`
        let body = line.split('[').nth(1).unwrap_or("");
        let mut tokens = body.split_whitespace();
        let first = tokens.next().unwrap_or("");
        let coords = if first.contains(',') {
            first
        } else {
            tokens.next().unwrap_or("")
        };
        if let Some((la, ln)) = coords.split_once(',') {
            if let (Ok(la), Ok(ln)) = (la.parse::<f64>(), ln.parse::<f64>()) {
                provider = Some(if first.contains(',') {
                    "unknown".to_string()
                } else {
                    first.to_string()
                });
                lat = Some(la);
                lng = Some(ln);
                break;
            }
        }
    }
    Ok(serde_json::json!({
        "provider": provider,
        "latitude": lat,
        "longitude": lng,
        "raw": dump,
    }))
}

/// Lightweight health probes so an agent can self-diagnose a device.
pub fn do_device_issues(serial: &str) -> Result<serde_json::Value, String> {
    let battery = adb_shell(serial, "dumpsys battery | grep -E 'level|status' | head -n 2")
        .unwrap_or_default();
    let storage = adb_shell(serial, "df /data | tail -n 1").unwrap_or_default();
    let level = battery
        .lines()
        .find(|line| line.contains("level"))
        .and_then(|line| line.split(':').nth(1))
        .and_then(|value| value.trim().parse::<i32>().ok());
    let mut checks = Vec::new();
    checks.push(serde_json::json!({
        "name": "battery",
        "ok": level.map_or(true, |value| value > 15),
        "detail": battery,
    }));
    checks.push(serde_json::json!({
        "name": "storage",
        "ok": !storage.is_empty(),
        "detail": storage,
    }));
    Ok(serde_json::json!({ "checks": checks }))
}

/// Stream a PNG screenshot straight into a local file (`exec-out screencap`).
pub fn do_save_screenshot(serial: &str, local_path: &str) -> Result<u64, String> {
    validate_serial(serial)?;
    let path = std::path::Path::new(local_path);
    if !path.is_absolute() {
        return Err("local path must be absolute".to_string());
    }
    let output = adb_command()
        .args(["-s", serial, "exec-out", "screencap", "-p"])
        .output()
        .map_err(|error| format!("screencap failed: {error}"))?;
    if output.stdout.len() < 64 {
        return Err("screencap returned no image data".to_string());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create dir failed: {e}"))?;
    }
    std::fs::write(path, &output.stdout).map_err(|e| format!("write failed: {e}"))?;
    Ok(output.stdout.len() as u64)
}

/// Pair/connect a network device (`adb connect host:port`).
pub fn do_connect(address: &str) -> Result<String, String> {
    let trimmed = address.trim();
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b':' | b'-' | b'[' | b']'))
        || !trimmed.contains(':')
    {
        return Err("address must look like host:port".to_string());
    }
    let output = adb_command()
        .args(["connect", trimmed])
        .output()
        .map_err(|error| format!("adb connect failed: {error}"))?;
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Reconnect a dropped device transport.
pub fn do_reconnect(serial: &str) -> Result<String, String> {
    validate_serial(serial)?;
    let output = adb_command()
        .args(["-s", serial, "reconnect"])
        .output()
        .map_err(|error| format!("adb reconnect failed: {error}"))?;
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Unpair a network-paired device (`adb unpair host:port`).
pub fn do_unpair(address: &str) -> Result<String, String> {
    let trimmed = address.trim();
    if !trimmed.contains(':') {
        return Err("address must look like host:port".to_string());
    }
    let output = adb_command()
        .args(["unpair", trimmed])
        .output()
        .map_err(|error| format!("adb unpair failed: {error}"))?;
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

// ---------------------------------------------------------------------------
// UI element tools backed by `uiautomator dump`.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ElementView {
    pub reference: String,
    pub text: String,
    pub resource_id: String,
    pub class_name: String,
    pub content_desc: String,
    pub bounds: [i32; 4],
}

fn xml_attr(node: &str, name: &str) -> String {
    let key = format!("{name}=\"");
    let Some(start) = node.find(&key) else {
        return String::new();
    };
    let rest = &node[start + key.len()..];
    let end = rest.find('"').unwrap_or(rest.len());
    rest[..end].to_string()
}

fn parse_bounds(raw: &str) -> [i32; 4] {
    let nums: Vec<i32> = raw
        .split(|c| c == ',' || c == '[' || c == ']')
        .filter_map(|token| token.trim().parse().ok())
        .collect();
    if nums.len() == 4 {
        [nums[0], nums[1], nums[2], nums[3]]
    } else {
        [0, 0, 0, 0]
    }
}

/// Parse a uiautomator dump into indexed elements; refs are `e<index>`.
pub fn parse_ui_xml(xml: &str) -> Vec<ElementView> {
    xml.split("<node")
        .skip(1)
        .enumerate()
        .map(|(index, node)| {
            let end = node.find('>').unwrap_or(node.len());
            let body = &node[..end];
            ElementView {
                reference: format!("e{index}"),
                text: xml_attr(body, "text"),
                resource_id: xml_attr(body, "resource-id"),
                class_name: xml_attr(body, "class"),
                content_desc: xml_attr(body, "content-desc"),
                bounds: parse_bounds(&xml_attr(body, "bounds")),
            }
        })
        .collect()
}

fn dump_elements(serial: &str) -> Result<Vec<ElementView>, String> {
    let xml = adb_shell(
        serial,
        "uiautomator dump /sdcard/slate-ui.xml >/dev/null 2>&1; cat /sdcard/slate-ui.xml",
    )?;
    if !xml.contains("<node") {
        return Err("uiautomator dump returned no nodes".to_string());
    }
    Ok(parse_ui_xml(&xml))
}

fn element_center(element: &ElementView) -> (i32, i32) {
    (
        (element.bounds[0] + element.bounds[2]) / 2,
        (element.bounds[1] + element.bounds[3]) / 2,
    )
}

fn find_element(
    elements: &[ElementView],
    text: Option<&str>,
    resource_id: Option<&str>,
) -> Option<ElementView> {
    elements
        .iter()
        .find(|element| {
            text.map_or(false, |needle| {
                !needle.is_empty()
                    && (element.text.contains(needle) || element.content_desc.contains(needle))
            }) || resource_id.map_or(false, |needle| {
                !needle.is_empty() && element.resource_id.contains(needle)
            })
        })
        .cloned()
}

fn element_by_ref(elements: &[ElementView], reference: &str) -> Result<ElementView, String> {
    elements
        .iter()
        .find(|element| element.reference == reference)
        .cloned()
        .ok_or_else(|| {
            format!(
                "ref {reference} not in current snapshot; call slate_list_elements again"
            )
        })
}

/// Snapshot the window hierarchy.
pub fn do_list_elements(serial: &str) -> Result<serde_json::Value, String> {
    let elements = dump_elements(serial)?;
    serde_json::to_value(&elements).map_err(|e| format!("serialize elements: {e}"))
}

/// One element by snapshot ref.
pub fn do_get_element(serial: &str, reference: &str) -> Result<serde_json::Value, String> {
    let elements = dump_elements(serial)?;
    let element = element_by_ref(&elements, reference)?;
    serde_json::to_value(&element).map_err(|e| format!("serialize element: {e}"))
}

/// Poll the hierarchy until a matcher hits or the timeout elapses.
pub fn do_wait_for_element(
    serial: &str,
    text: Option<&str>,
    resource_id: Option<&str>,
    timeout_ms: u64,
) -> Result<serde_json::Value, String> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
    loop {
        if let Ok(elements) = dump_elements(serial) {
            if let Some(element) = find_element(&elements, text, resource_id) {
                return serde_json::to_value(&element)
                    .map_err(|e| format!("serialize element: {e}"));
            }
        }
        if std::time::Instant::now() >= deadline {
            return Err("element not found before timeout".to_string());
        }
        std::thread::sleep(std::time::Duration::from_millis(400));
    }
}

/// Tap the center of a snapshot ref via `input tap`.
pub fn do_tap_element(serial: &str, reference: &str) -> Result<bool, String> {
    let elements = dump_elements(serial)?;
    let element = element_by_ref(&elements, reference)?;
    let (x, y) = element_center(&element);
    adb_shell(serial, &format!("input tap {x} {y}"))?;
    Ok(true)
}

/// Escape text for `adb shell input text`: spaces become %s and shell
/// metacharacters are dropped (input text is ASCII-only anyway).
pub fn escape_input_text(text: &str) -> Result<String, String> {
    let escaped: String = text
        .chars()
        .map(|ch| match ch {
            ' ' => "%s".to_string(),
            c if c.is_ascii_alphanumeric()
                || matches!(c, '.' | ',' | '-' | '_' | '@' | ':' | '/' | '=' | '+' | ';' | '!' | '?' | '#' | '*' | '%') =>
            {
                c.to_string()
            }
            _ => String::new(),
        })
        .collect();
    if escaped.is_empty() {
        return Err("text has no typeable ASCII characters".to_string());
    }
    Ok(escaped)
}

/// Tap a snapshot ref then type ASCII text (`input text`; spaces become %s).
pub fn do_fill_element(
    serial: &str,
    reference: &str,
    text: &str,
) -> Result<bool, String> {
    let elements = dump_elements(serial)?;
    let element = element_by_ref(&elements, reference)?;
    let (x, y) = element_center(&element);
    adb_shell(serial, &format!("input tap {x} {y}"))?;
    let escaped = escape_input_text(text)?;
    adb_shell(serial, &format!("input text {escaped}"))?;
    Ok(true)
}

/// Swipe up until a matcher is visible (bounded swipes).
pub fn do_scroll_to_element(
    serial: &str,
    text: Option<&str>,
    resource_id: Option<&str>,
    max_swipes: u64,
) -> Result<serde_json::Value, String> {
    for attempt in 0..=max_swipes {
        if let Ok(elements) = dump_elements(serial) {
            if let Some(element) = find_element(&elements, text, resource_id) {
                return Ok(serde_json::json!({ "element": element, "swipes": attempt }));
            }
        }
        if attempt == max_swipes {
            break;
        }
        adb_shell(serial, "input swipe 540 1600 540 700 300")?;
        std::thread::sleep(std::time::Duration::from_millis(350));
    }
    Err("element not found after scrolling".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ui_xml_nodes() {
        let xml = r#"<hierarchy><node index="0" text="你好" resource-id="com.app:id/title" class="android.widget.TextView" content-desc="" bounds="[10,20][30,40]" /><node index="1" text="" resource-id="" class="android.widget.Button" content-desc="确认" bounds="[0,0][100,100]" /></hierarchy>"#;
        let elements = parse_ui_xml(xml);
        assert_eq!(elements.len(), 2);
        assert_eq!(elements[0].reference, "e0");
        assert_eq!(elements[0].text, "你好");
        assert_eq!(elements[0].bounds, [10, 20, 30, 40]);
        assert_eq!(elements[1].content_desc, "确认");
        let found = find_element(&elements, Some("确"), None);
        assert_eq!(found.map(|e| e.reference), Some("e1".to_string()));
    }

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
