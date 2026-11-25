//! Process-global session state for MCP IPC tools.
//!
//! The IPC server thread lives outside the Tauri command lifecycle, so the
//! small pieces of state an agent session needs (selected device, running
//! recordings, control lease) live in `OnceLock` statics instead of
//! `tauri::State`. Every entry is bounded: recordings carry a device-side
//! time limit and the lease is a single slot an agent must release.

use std::collections::HashMap;
use std::process::Command;
use std::sync::{Mutex, OnceLock};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

use serde::Serialize;

fn adb_command() -> Command {
    let mut command = Command::new("adb");
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    command
}

// ---------------------------------------------------------------------------
// Selected device: `select_device` pins a default serial for later calls that
// omit one, mirroring the device picker in the GUI.
// ---------------------------------------------------------------------------

static SELECTED: OnceLock<Mutex<Option<String>>> = OnceLock::new();

fn selected_slot() -> &'static Mutex<Option<String>> {
    SELECTED.get_or_init(|| Mutex::new(None))
}

pub fn selected_serial() -> Option<String> {
    selected_slot().lock().ok().and_then(|guard| guard.clone())
}

pub fn set_selected(serial: &str) {
    if let Ok(mut guard) = selected_slot().lock() {
        *guard = Some(serial.to_string());
    }
}

// ---------------------------------------------------------------------------
// Recording tasks: `start_recording` spawns a bounded `screenrecord` on the
// device; `stop_recording` finalizes it with SIGINT and pulls the MP4.
// ---------------------------------------------------------------------------

const MAX_SECONDS: u64 = 180;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskView {
    pub task_id: String,
    pub kind: String,
    pub status: String,
    pub detail: Option<String>,
    pub path: Option<String>,
    pub bytes: Option<u64>,
}

struct RecordingTask {
    serial: String,
    remote: String,
    worker: Option<std::thread::JoinHandle<()>>,
    view: TaskView,
}

static TASKS: OnceLock<Mutex<HashMap<String, RecordingTask>>> = OnceLock::new();

fn tasks() -> &'static Mutex<HashMap<String, RecordingTask>> {
    TASKS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn validate_task_id(task_id: &str) -> Result<(), String> {
    if task_id.trim().is_empty()
        || !task_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err("taskId must be alphanumeric (plus - _ .)".to_string());
    }
    Ok(())
}

pub fn start_recording(task_id: &str, serial: &str, seconds: u64) -> Result<TaskView, String> {
    validate_task_id(task_id)?;
    if serial.trim().is_empty() {
        return Err("serial is required".to_string());
    }
    let seconds = seconds.clamp(1, MAX_SECONDS);
    let remote = format!("/sdcard/slate-{task_id}.mp4");
    let mut map = tasks().lock().map_err(|_| "task registry poisoned".to_string())?;
    if map
        .get(task_id)
        .map_or(false, |task| task.view.status == "running")
    {
        return Err(format!("task {task_id} is already running"));
    }
    let serial_owned = serial.to_string();
    let remote_owned = remote.clone();
    let worker = std::thread::spawn(move || {
        let _ = adb_command()
            .args([
                "-s",
                &serial_owned,
                "shell",
                "screenrecord",
                "--time-limit",
                &seconds.to_string(),
                &remote_owned,
            ])
            .status();
    });
    let view = TaskView {
        task_id: task_id.to_string(),
        kind: "recording".to_string(),
        status: "running".to_string(),
        detail: Some(format!("up to {seconds}s on {serial}")),
        path: None,
        bytes: None,
    };
    map.insert(
        task_id.to_string(),
        RecordingTask {
            serial: serial.to_string(),
            remote,
            worker: Some(worker),
            view: view.clone(),
        },
    );
    Ok(view)
}

/// Finalize a running recording and pull the artifact into `data_dir`.
pub fn stop_recording(task_id: &str, data_dir: &std::path::Path) -> Result<TaskView, String> {
    validate_task_id(task_id)?;
    let (serial, remote, worker) = {
        let mut map = tasks().lock().map_err(|_| "task registry poisoned".to_string())?;
        let task = map
            .get_mut(task_id)
            .ok_or_else(|| format!("unknown task {task_id}"))?;
        if task.view.status != "running" {
            return Ok(task.view.clone());
        }
        (task.serial.clone(), task.remote.clone(), task.worker.take())
    };
    // SIGINT lets screenrecord finalize the MP4 header before exiting.
    let _ = adb_command()
        .args(["-s", &serial, "shell", "kill -2 $(pidof screenrecord)"])
        .status();
    if let Some(worker) = worker {
        let _ = worker.join();
    }
    let output = adb_command()
        .args(["-s", &serial, "exec-out", "cat", &remote])
        .output()
        .map_err(|error| format!("pull failed: {error}"))?;
    let bytes = output.stdout.len() as u64;
    let mut map = tasks().lock().map_err(|_| "task registry poisoned".to_string())?;
    let task = map
        .get_mut(task_id)
        .ok_or_else(|| format!("unknown task {task_id}"))?;
    if bytes > 512 {
        let local = data_dir.join(format!("recording-{task_id}.mp4"));
        match std::fs::write(&local, &output.stdout) {
            Ok(()) => {
                task.view.status = "done".to_string();
                task.view.path = Some(local.to_string_lossy().to_string());
                task.view.bytes = Some(bytes);
                task.view.detail = None;
            }
            Err(error) => {
                task.view.status = "failed".to_string();
                task.view.detail = Some(format!("write failed: {error}"));
            }
        }
    } else {
        task.view.status = "failed".to_string();
        task.view.detail = Some("device returned no recording data".to_string());
    }
    Ok(task.view.clone())
}

pub fn get_task(task_id: &str) -> Result<TaskView, String> {
    let map = tasks().lock().map_err(|_| "task registry poisoned".to_string())?;
    map.get(task_id)
        .map(|task| task.view.clone())
        .ok_or_else(|| format!("unknown task {task_id}"))
}

/// Stop a recording and drop the device-side artifact.
pub fn cancel_task(task_id: &str) -> Result<TaskView, String> {
    validate_task_id(task_id)?;
    let (serial, remote) = {
        let mut map = tasks().lock().map_err(|_| "task registry poisoned".to_string())?;
        let task = map
            .get_mut(task_id)
            .ok_or_else(|| format!("unknown task {task_id}"))?;
        if task.view.status == "running" {
            (task.serial.clone(), task.remote.clone())
        } else {
            return Ok(task.view.clone());
        }
    };
    let _ = adb_command()
        .args(["-s", &serial, "shell", "kill -2 $(pidof screenrecord)"])
        .status();
    let _ = adb_command()
        .args(["-s", &serial, "shell", "rm", "-f", &remote])
        .status();
    let mut map = tasks().lock().map_err(|_| "task registry poisoned".to_string())?;
    let task = map.get_mut(task_id).expect("task exists");
    if let Some(worker) = task.worker.take() {
        let _ = worker.join();
    }
    task.view.status = "cancelled".to_string();
    task.view.detail = Some("cancelled by agent".to_string());
    Ok(task.view.clone())
}

// ---------------------------------------------------------------------------
// Control lease: a single coordination slot so an agent declares exclusive
// control (and releases it). Over IPC there is exactly one agent session.
// ---------------------------------------------------------------------------

static LEASE: OnceLock<Mutex<Option<(String, String)>>> = OnceLock::new();

fn lease_slot() -> &'static Mutex<Option<(String, String)>> {
    LEASE.get_or_init(|| Mutex::new(None))
}

pub fn request_control(reason: &str) -> serde_json::Value {
    let token = format!(
        "lease-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    );
    let mut guard = lease_slot().lock().expect("lease slot poisoned");
    let granted = guard.is_none();
    if granted {
        *guard = Some((token.clone(), reason.to_string()));
    }
    serde_json::json!({
        "granted": granted,
        "lease": token,
        "note": if granted { "exclusive control granted until release_control" } else { "a lease is already held; release it first" },
    })
}

pub fn release_control() -> serde_json::Value {
    let mut guard = lease_slot().lock().expect("lease slot poisoned");
    let held = guard.take().is_some();
    serde_json::json!({ "released": held })
}

pub fn request_human_action(reason: &str) -> serde_json::Value {
    serde_json::json!({
        "requested": true,
        "reason": reason,
        "note": "the desktop UI shows this request; the agent should wait for the human before continuing",
    })
}
