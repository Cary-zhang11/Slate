use serde::Serialize;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AppStatus {
    name: String,
    phase: String,
    devices_ready: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct FeatureStatus {
    mcp_enabled: bool,
    trusted_projects: usize,
    active_sessions: usize,
}

#[tauri::command]
fn device_console_status() -> AppStatus {
    AppStatus {
        name: "Device Console".to_string(),
        phase: "skeleton".to_string(),
        devices_ready: false,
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

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            device_console_status,
            device_console_features
        ])
        .run(tauri::generate_context!())
        .expect("error while running Device Console");
}
