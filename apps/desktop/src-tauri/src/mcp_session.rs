//! Process-global session state for MCP IPC tools.
//!
//! The IPC server thread lives outside the Tauri command lifecycle, so the
//! small pieces of state an agent session needs (selected device, running
//! recordings, control lease) live in `OnceLock` statics instead of
//! `tauri::State`. Every entry is bounded: recordings carry a device-side
//! time limit and the lease is a single slot an agent must release.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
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
// device, or the bundled scrcpy when the device lacks that binary. The scrcpy
// channel records host-side and finalizes at the time limit (an early stop
// would corrupt the MP4, so it is reported instead of simulated).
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
    /// `screenrecord` (device-side) or `scrcpy` (host-side fallback).
    channel: String,
    /// Device-side artifact path (screenrecord channel only).
    remote: String,
    /// Host-side recording file (scrcpy channel only).
    host_file: Option<PathBuf>,
    /// scrcpy client pid so `cancel_task` can kill it headlessly.
    pid: Option<u32>,
    worker: Option<std::thread::JoinHandle<()>>,
    view: TaskView,
}

static TASKS: OnceLock<Mutex<HashMap<String, RecordingTask>>> = OnceLock::new();
/// Bounded task ledger. Finished tasks are kept so an agent can still query
/// them, but a long-running session must not grow the map without limit; past
/// this many terminal tasks the oldest are evicted.
const MAX_TERMINAL_TASKS: usize = 64;

fn tasks() -> &'static Mutex<HashMap<String, RecordingTask>> {
    TASKS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Insert a task and evict the oldest terminal entries when the ledger exceeds
/// `MAX_TERMINAL_TASKS`. Running tasks are never evicted.
fn insert_bounded(map: &mut HashMap<String, RecordingTask>, task_id: &str, task: RecordingTask) {
    map.insert(task_id.to_string(), task);
    let terminal: Vec<String> = map
        .iter()
        .filter(|(_, task)| task.view.status != "running")
        .map(|(id, _)| id.clone())
        .collect();
    if terminal.len() > MAX_TERMINAL_TASKS {
        // Ids are caller-chosen; evict in id order as a stable, bounded policy.
        let mut sorted = terminal;
        sorted.sort();
        for id in sorted.into_iter().take(map.len().saturating_sub(MAX_TERMINAL_TASKS)) {
            map.remove(&id);
        }
    }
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
    {
        let map = tasks().lock().map_err(|_| "task registry poisoned".to_string())?;
        if map
            .get(task_id)
            .map_or(false, |task| task.view.status == "running")
        {
            return Err(format!("task {task_id} is already running"));
        }
    }

    // A transport error in the probe surfaces as an error; a false answer
    // (device has no screenrecord) selects the scrcpy fallback.
    let use_scrcpy = !crate::recording::screenrecord_on_path(serial)?;
    let channel = if use_scrcpy { "scrcpy" } else { "screenrecord" };

    let mut entry = RecordingTask {
        serial: serial.to_string(),
        channel: channel.to_string(),
        remote: String::new(),
        host_file: None,
        pid: None,
        worker: None,
        view: TaskView {
            task_id: task_id.to_string(),
            kind: "recording".to_string(),
            status: "running".to_string(),
            detail: Some(format!("{channel} channel · up to {seconds}s on {serial}")),
            path: None,
            bytes: None,
        },
    };

    if use_scrcpy {
        let exe = crate::scrcpy_tools::scrcpy_exe().map_err(|e| {
            format!("device lacks screenrecord and the bundled scrcpy is unavailable: {e}")
        })?;
        let seconds = seconds.max(5);
        let host_file = std::env::temp_dir().join(format!("slate-{task_id}.mp4"));
        let _ = fs::remove_file(&host_file);
        let record_arg = format!("--record={}", host_file.to_string_lossy());
        let limit_arg = format!("--time-limit={seconds}");
        let serial_owned = serial.to_string();
        let mut command = Command::new(exe);
        #[cfg(windows)]
        command.creation_flags(0x0800_0000);
        // Log stderr to a temp file so a hung/failed scrcpy is diagnosable
        // (the MCP channel has no UI surface for console output).
        let log_file = std::env::temp_dir().join(format!("slate-{task_id}.scrcpy.log"));
        let _ = fs::remove_file(&log_file);
        let mut child = command
            .args([
                "-s", &serial_owned, "--no-window", "--no-control", "--no-audio",
                &record_arg, &limit_arg,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(match fs::File::create(&log_file) {
                Ok(f) => Stdio::from(f),
                Err(_) => Stdio::null(),
            })
            .spawn()
            .map_err(|e| format!("failed to start scrcpy recorder: {e}"))?;
        entry.pid = Some(child.id());
        entry.host_file = Some(host_file.clone());
        entry.view.detail = Some(format!("scrcpy channel · finalizes at {seconds}s on {serial}"));
        let view = entry.view.clone();
        map_insert(task_id, entry);

        // A worker waits for the bounded process and marks the task done with
        // the host-side artifact path. The wait is bounded (time-limit plus
        // startup margin) so a wedged scrcpy becomes a failure instead of a
        // task stuck "running" forever.
        let task_id_owned = task_id.to_string();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(seconds + 20);
        let worker = std::thread::spawn(move || {
            let mut timed_out = false;
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) => {
                        if std::time::Instant::now() >= deadline {
                            let _ = child.kill();
                            let _ = child.wait();
                            timed_out = true;
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(150));
                    }
                    Err(_) => break,
                }
            }
            if let Ok(mut map) = tasks().lock() {
                if let Some(task) = map.get_mut(&task_id_owned) {
                    if task.view.status == "running" {
                        if timed_out {
                            let _ = fs::remove_file(&host_file);
                            task.view.status = "failed".to_string();
                            task.view.detail = Some("scrcpy did not finish within the time limit".to_string());
                        } else {
                            task.view.status = "done".to_string();
                            task.view.path = Some(host_file.to_string_lossy().to_string());
                            task.view.bytes = fs::metadata(&host_file).ok().map(|m| m.len());
                            task.view.detail = None;
                        }
                    }
                }
            }
        });
        set_worker(task_id, worker);
        return Ok(view);
    }

    // screenrecord channel: a bounded process on the device, finalized by SIGINT.
    let remote = format!("/sdcard/slate-{task_id}.mp4");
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
    entry.remote = remote;
    entry.worker = Some(worker);
    let view = entry.view.clone();
    map_insert(task_id, entry);
    Ok(view)
}

fn map_insert(task_id: &str, task: RecordingTask) {
    if let Ok(mut map) = tasks().lock() {
        insert_bounded(&mut map, task_id, task);
    }
}

fn set_worker(task_id: &str, worker: std::thread::JoinHandle<()>) {
    if let Ok(mut map) = tasks().lock() {
        if let Some(task) = map.get_mut(task_id) {
            task.worker = Some(worker);
        }
    }
}

/// Finalize a recording and pull the artifact into `data_dir`. The scrcpy
/// channel finalizes itself at the time limit; stopping before then reports the
/// pending completion instead of truncating the MP4.
pub fn stop_recording(task_id: &str, data_dir: &std::path::Path) -> Result<TaskView, String> {
    validate_task_id(task_id)?;
    let (channel, status) = {
        let map = tasks().lock().map_err(|_| "task registry poisoned".to_string())?;
        let task = map
            .get(task_id)
            .ok_or_else(|| format!("unknown task {task_id}"))?;
        (task.channel.clone(), task.view.status.clone())
    };

    if channel == "scrcpy" {
        return stop_scrcpy_recording(task_id, data_dir, &status);
    }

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
        .map_err(|error| {
            let message = error.to_string();
            // Attribute a transport failure to disk-full vs. device-gone so a
            // task detail says why the take was lost instead of "pull failed".
            match crate::recording::classify_interrupt(&message) {
                Some(reason) => reason.message().to_string(),
                None => format!("pull failed: {message}"),
            }
        })?;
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
                // A full host disk is the common cause; name it explicitly so
                // the agent can free space and retry instead of seeing "write".
                task.view.detail = Some(match crate::recording::classify_interrupt(&error.to_string()) {
                    Some(reason) => reason.message().to_string(),
                    None => format!("write failed: {error}"),
                });
            }
        }
    } else {
        task.view.status = "failed".to_string();
        task.view.detail = Some("device returned no recording data".to_string());
    }
    Ok(task.view.clone())
}

/// scrcpy channel: the worker finalizes to a temp file at the time limit;
/// `stop` moves it into `data_dir` once done, or reports pending completion.
fn stop_scrcpy_recording(
    task_id: &str,
    data_dir: &std::path::Path,
    status: &str,
) -> Result<TaskView, String> {
    let snapshot = |task_id: &str| -> Result<TaskView, String> {
        let map = tasks().lock().map_err(|_| "task registry poisoned".to_string())?;
        map.get(task_id)
            .map(|task| task.view.clone())
            .ok_or_else(|| format!("unknown task {task_id}"))
    };
    match status {
        "done" => {
            let host_file = {
                let map = tasks().lock().map_err(|_| "task registry poisoned".to_string())?;
                map.get(task_id).and_then(|t| t.host_file.clone())
            };
            let Some(src) = host_file else {
                let mut view = snapshot(task_id)?;
                view.status = "failed".to_string();
                view.detail = Some("recording artifact is missing".to_string());
                return Ok(view);
            };
            let dst = data_dir.join(format!("recording-{task_id}.mp4"));
            if fs::rename(&src, &dst).is_err() && fs::copy(&src, &dst).is_err() {
                let mut view = snapshot(task_id)?;
                view.status = "failed".to_string();
                view.detail = Some("failed to move recording into data dir".to_string());
                return Ok(view);
            }
            let _ = fs::remove_file(&src);
            let mut view = snapshot(task_id)?;
            view.path = Some(dst.to_string_lossy().to_string());
            view.bytes = fs::metadata(&dst).ok().map(|m| m.len());
            if let Ok(mut map) = tasks().lock() {
                if let Some(task) = map.get_mut(task_id) {
                    task.view = view.clone();
                }
            }
            Ok(view)
        }
        "running" => {
            let mut view = snapshot(task_id)?;
            view.detail = Some(
                "scrcpy channel finalizes at the time limit; use cancel_task to abort early"
                    .to_string(),
            );
            Ok(view)
        }
        _ => snapshot(task_id),
    }
}

fn kill_pid(pid: u32) {
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/F"])
            .status();
    }
    #[cfg(not(windows))]
    {
        let _ = Command::new("kill").args(["-9", &pid.to_string()]).status();
    }
}

pub fn get_task(task_id: &str) -> Result<TaskView, String> {
    {
        let map = tasks().lock().map_err(|_| "task registry poisoned".to_string())?;
        if let Some(task) = map.get(task_id) {
            return Ok(task.view.clone());
        }
    }
    // Not a recording: build tasks are registered by the GUI build flow in a
    // parallel ledger, so an agent observes GUI-initiated builds too.
    crate::project_build::get_build_task(task_id)
}

/// Stop a recording and drop the artifact (device-side for screenrecord,
/// host-side for scrcpy).
pub fn cancel_task(task_id: &str) -> Result<TaskView, String> {
    validate_task_id(task_id)?;
    // Build tasks live in a parallel ledger with their own kill path (scoped to
    // the build process tree); recordings are handled below.
    let is_recording = {
        let map = tasks().lock().map_err(|_| "task registry poisoned".to_string())?;
        map.contains_key(task_id)
    };
    if !is_recording {
        return crate::project_build::cancel_build_task(task_id);
    }
    let (channel, pid) = {
        let map = tasks().lock().map_err(|_| "task registry poisoned".to_string())?;
        let task = map
            .get(task_id)
            .ok_or_else(|| format!("unknown task {task_id}"))?;
        (task.channel.clone(), task.pid)
    };

    if channel == "scrcpy" {
        if let Some(pid) = pid {
            kill_pid(pid);
        }
        let worker = {
            let mut map = tasks().lock().map_err(|_| "task registry poisoned".to_string())?;
            let task = map
                .get_mut(task_id)
                .ok_or_else(|| format!("unknown task {task_id}"))?;
            if task.view.status == "running" {
                task.worker.take()
            } else {
                None
            }
        };
        if let Some(worker) = worker {
            let _ = worker.join();
        }
        let host_file = {
            let map = tasks().lock().map_err(|_| "task registry poisoned".to_string())?;
            map.get(task_id).and_then(|t| t.host_file.clone())
        };
        if let Some(host) = host_file {
            let _ = fs::remove_file(&host);
        }
        let mut map = tasks().lock().map_err(|_| "task registry poisoned".to_string())?;
        let task = map
            .get_mut(task_id)
            .ok_or_else(|| format!("unknown task {task_id}"))?;
        task.view.status = "cancelled".to_string();
        task.view.detail = Some("cancelled by agent".to_string());
        return Ok(task.view.clone());
    }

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

#[cfg(test)]
mod tests {
    use super::*;

    fn task(task_id: &str, status: &str) -> RecordingTask {
        RecordingTask {
            serial: "S1".to_string(),
            channel: "screenrecord".to_string(),
            remote: String::new(),
            host_file: None,
            pid: None,
            worker: None,
            view: TaskView {
                task_id: task_id.to_string(),
                kind: "recording".to_string(),
                status: status.to_string(),
                detail: None,
                path: None,
                bytes: None,
            },
        }
    }

    #[test]
    fn terminal_tasks_are_evicted_past_the_cap() {
        let mut map: HashMap<String, RecordingTask> = HashMap::new();
        for i in 0..(MAX_TERMINAL_TASKS + 10) {
            insert_bounded(&mut map, &format!("task-{i:03}"), task(&format!("task-{i:03}"), "done"));
        }
        // The ledger never grows past the cap; oldest ids are dropped first.
        assert_eq!(map.len(), MAX_TERMINAL_TASKS);
        assert!(!map.contains_key("task-000"));
        assert!(map.contains_key(&format!("task-{:03}", MAX_TERMINAL_TASKS + 9)));
    }

    #[test]
    fn running_tasks_are_never_evicted() {
        let mut map: HashMap<String, RecordingTask> = HashMap::new();
        insert_bounded(&mut map, "live", task("live", "running"));
        // Push many terminal tasks; the running one must survive.
        for i in 0..(MAX_TERMINAL_TASKS + 5) {
            insert_bounded(&mut map, &format!("t-{i:03}"), task(&format!("t-{i:03}"), "done"));
        }
        assert!(map.contains_key("live"));
        assert_eq!(
            map.values().filter(|t| t.view.status == "running").count(),
            1
        );
    }

    #[test]
    fn task_id_validation_rejects_unsafe_input() {
        assert!(validate_task_id("ok-1").is_ok());
        assert!(validate_task_id("").is_err());
        assert!(validate_task_id("../escape").is_err());
    }
}
