use serde::Serialize;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AppStatus {
    name: String,
    phase: String,
    devices_ready: bool,
}

#[tauri::command]
fn device_console_status() -> AppStatus {
    AppStatus {
        name: "Device Console".to_string(),
        phase: "skeleton".to_string(),
        devices_ready: false,
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![device_console_status])
        .run(tauri::generate_context!())
        .expect("error while running Device Console");
}
