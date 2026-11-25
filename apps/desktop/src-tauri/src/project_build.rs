use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::sync::{Mutex, OnceLock};

use crate::mcp_session::TaskView;
use device_console_projects::artifacts::resolve_apks;
use device_console_projects::discovery::inspect_project;
use device_console_projects::project::{BuildTask, ProjectKind};
use device_console_projects::runner::BoundedBuildLog;
use serde::Serialize;

const LOG_CAPACITY: usize = 500;

/// The single in-flight build, if any. Only builds started by this module are
/// tracked, so cancellation never touches an unrelated process (an IDE's
/// Gradle daemon, another terminal's build).
static ACTIVE_BUILD: OnceLock<Mutex<Option<ActiveBuild>>> = OnceLock::new();

struct ActiveBuild {
    /// Task id this build is registered under, so cancellation can be matched.
    task_id: String,
    /// The spawned wrapper process; the PID scopes the kill to our own tree
    /// (`taskkill /T` / process-group kill), never touching an IDE's daemon.
    child: Child,
}

fn active_build() -> &'static Mutex<Option<ActiveBuild>> {
    ACTIVE_BUILD.get_or_init(|| Mutex::new(None))
}

/// Bounded ledger of build task views so `get_task`/`cancel_task` (MCP) observe
/// and manage builds uniformly with recordings. The build command is the sole
/// writer; cancellation only triggers the process kill and lets the command
/// observe the exit, so there is no status-write race.
static BUILD_TASKS: OnceLock<Mutex<HashMap<String, TaskView>>> = OnceLock::new();
/// Terminal build tasks are kept for after-the-fact query, but a long session
/// must not grow without limit; past this many, the oldest are evicted.
const MAX_BUILD_TASKS: usize = 64;

fn build_tasks() -> &'static Mutex<HashMap<String, TaskView>> {
    BUILD_TASKS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn insert_build_task(view: TaskView) {
    if let Ok(mut map) = build_tasks().lock() {
        map.insert(view.task_id.clone(), view);
        let terminal: Vec<String> = map
            .iter()
            .filter(|(_, task)| task.status != "running")
            .map(|(id, _)| id.clone())
            .collect();
        if terminal.len() > MAX_BUILD_TASKS {
            let mut sorted = terminal;
            sorted.sort();
            for id in sorted
                .into_iter()
                .take(map.len().saturating_sub(MAX_BUILD_TASKS))
            {
                map.remove(&id);
            }
        }
    }
}

fn update_build_task(task_id: &str, update: impl FnOnce(&mut TaskView)) {
    if let Ok(mut map) = build_tasks().lock() {
        if let Some(task) = map.get_mut(task_id) {
            update(task);
        }
    }
}

/// Read a build task by id (used by `get_task` when it is not a recording).
pub(crate) fn get_build_task(task_id: &str) -> Result<TaskView, String> {
    let map = build_tasks()
        .lock()
        .map_err(|_| "build task registry poisoned".to_string())?;
    map.get(task_id)
        .cloned()
        .ok_or_else(|| format!("unknown task {task_id}"))
}

/// Kill the tracked build process tree. Returns the cancelled build's task id
/// when a build was running. Extracted so both the GUI cancel command and the
/// MCP `cancel_task` share one kill path scoped to our own process tree.
fn kill_active_build() -> Result<Option<String>, String> {
    let mut guard = active_build()
        .lock()
        .map_err(|_| "build registry poisoned".to_string())?;
    let Some(active) = guard.as_mut() else {
        return Ok(None);
    };
    let pid = active.child.id();
    let task_id = active.task_id.clone();
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(not(windows))]
    {
        let _ = Command::new("kill")
            .args(["-TERM", &format!("-{pid}")])
            .status();
    }
    // Bounded wait so a stubborn process cannot hang the caller; the async
    // waiter also observes exit and clears the registry.
    for _ in 0..40 {
        match active.child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(50)),
            Err(_) => break,
        }
    }
    Ok(Some(task_id))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectPlanView {
    pub path: String,
    pub kind: String,
    pub trusted: bool,
    pub tasks: Vec<String>,
}

fn task_label(task: &BuildTask) -> &'static str {
    match task {
        BuildTask::AssembleDebug => "assembleDebug",
        BuildTask::InstallDebug => "installDebug",
        BuildTask::XcodeBuild => "xcodebuild",
        BuildTask::Test => "test",
    }
}

/// Statically inspect a project path. Never executes anything; the returned
/// plan is untrusted and the UI must show an explicit trust step before build.
#[tauri::command]
pub fn device_console_inspect_project(path: String) -> Result<ProjectPlanView, String> {
    let project = inspect_project(&path)?;
    let kind = match project.kind() {
        ProjectKind::Gradle => "gradle",
        ProjectKind::Xcode => "xcode",
    };
    Ok(ProjectPlanView {
        path: path.clone(),
        kind: kind.to_string(),
        trusted: false,
        tasks: Vec::new(),
    })
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildRunView {
    pub path: String,
    /// Task id under which this build is registered, queryable via get_task.
    pub task_id: String,
    pub phase: String,
    pub success: bool,
    /// Primary installable APK (base/universal), resolved from build output.
    pub artifact: Option<String>,
    /// Full install set; more than one entry means a split-APK install.
    pub artifact_files: Vec<String>,
    pub lines: Vec<String>,
    pub dropped: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallView {
    pub serial: String,
    pub success: bool,
    /// True when the artifacts were installed with `install-multiple`.
    pub split: bool,
    pub files: Vec<String>,
    pub output: String,
}

fn parse_task(task: &str) -> Result<BuildTask, String> {
    match task {
        "assembleDebug" => Ok(BuildTask::AssembleDebug),
        "installDebug" => Ok(BuildTask::InstallDebug),
        "test" => Ok(BuildTask::Test),
        "xcodebuild" => Ok(BuildTask::XcodeBuild),
        _ => Err("unsupported build task".to_string()),
    }
}

/// Run a project build after explicit user trust.
///
/// Safety: only a whitelisted task may run, the executable must be the
/// project's own `gradlew.bat` (Windows) inside the given path, and arguments
/// are fixed. No shell is used and no global process cleanup is performed.
#[tauri::command]
pub async fn device_console_build_project(
    path: String,
    task: String,
    trusted: bool,
) -> Result<BuildRunView, String> {
    if !trusted {
        return Err("project must be explicitly trusted before build".to_string());
    }
    let project = inspect_project(&path)?;
    if project.kind() != ProjectKind::Gradle {
        return Err("only Gradle builds are currently executable".to_string());
    }
    let build_task = parse_task(&task)?;
    let available = project.build_tasks().map_err(|e| e.to_string())?;
    if !available.contains(&build_task) {
        return Err("task is not available for this project".to_string());
    }

    let root = PathBuf::from(&path);
    let wrapper: PathBuf = if cfg!(windows) {
        root.join("gradlew.bat")
    } else {
        root.join("gradlew")
    };
    if !wrapper.is_file() {
        return Err("gradle wrapper not found".to_string());
    }
    if active_build()
        .lock()
        .map_err(|_| "build registry poisoned".to_string())?
        .is_some()
    {
        return Err("another build is already running; cancel it first".to_string());
    }

    let mut command = Command::new(&wrapper);
    command
        .current_dir(&root)
        .arg(task_label(&build_task))
        .arg("--no-daemon")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);

    let mut child = command
        .spawn()
        .map_err(|error| format!("failed to start gradle: {error}"))?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    // Register the build as a task so it is queryable/cancellable via the same
    // get_task/cancel_task surface as recordings.
    let task_id = format!(
        "build-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    );
    insert_build_task(TaskView {
        task_id: task_id.clone(),
        kind: "build".to_string(),
        status: "running".to_string(),
        detail: Some(format!("{} · {}", task_label(&build_task), path)),
        path: None,
        bytes: None,
    });

    // Drain both pipes on their own threads so a chatty build cannot deadlock
    // on a full pipe buffer while we wait for exit.
    let out_handle = stdout.map(|pipe| {
        std::thread::spawn(move || {
            use std::io::Read;
            let mut buf = String::new();
            let mut pipe = pipe;
            let mut chunk = [0u8; 4096];
            loop {
                match pipe.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => buf.push_str(&String::from_utf8_lossy(&chunk[..n])),
                }
                // A runaway log must not exhaust memory before the log is
                // bounded; keep a generous ceiling far above LOG_CAPACITY.
                if buf.len() > 4 * 1024 * 1024 {
                    buf.truncate(4 * 1024 * 1024);
                    break;
                }
            }
            buf
        })
    });
    let err_handle = stderr.map(|pipe| {
        std::thread::spawn(move || {
            use std::io::Read;
            let mut buf = String::new();
            let mut pipe = pipe;
            let mut chunk = [0u8; 4096];
            loop {
                match pipe.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => buf.push_str(&String::from_utf8_lossy(&chunk[..n])),
                }
                if buf.len() > 4 * 1024 * 1024 {
                    buf.truncate(4 * 1024 * 1024);
                    break;
                }
            }
            buf
        })
    });

    *active_build()
        .lock()
        .map_err(|_| "build registry poisoned".to_string())? = Some(ActiveBuild {
        task_id: task_id.clone(),
        child,
    });

    // Wait without blocking the async runtime; cancellation flips the process
    // out from under us, so a non-zero/missing status is reported as cancelled.
    let status = tauri::async_runtime::spawn_blocking(|| {
        loop {
            {
                let mut guard = match active_build().lock() {
                    Ok(guard) => guard,
                    Err(_) => return None,
                };
                let Some(active) = guard.as_mut() else {
                    return None;
                };
                match active.child.try_wait() {
                    Ok(Some(status)) => return Some(status),
                    Ok(None) => {}
                    Err(_) => return None,
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(120));
        }
    })
    .await
    .map_err(|error| format!("build wait failed: {error}"))?;

    let stdout_text = out_handle
        .map(|handle| handle.join().unwrap_or_default())
        .unwrap_or_default();
    let stderr_text = err_handle
        .map(|handle| handle.join().unwrap_or_default())
        .unwrap_or_default();

    // Reap and clear the registry so the next build can start.
    {
        let mut guard = active_build()
            .lock()
            .map_err(|_| "build registry poisoned".to_string())?;
        if let Some(mut active) = guard.take() {
            let _ = active.child.try_wait();
        }
    }

    let mut log = BoundedBuildLog::new(LOG_CAPACITY).expect("static capacity");
    for line in stdout_text.lines().chain(stderr_text.lines()) {
        log.push(line);
    }
    let lines: Vec<String> = log.entries().map(str::to_string).collect();

    let Some(status) = status else {
        update_build_task(&task_id, |task| {
            task.status = "cancelled".to_string();
            task.detail = Some("cancelled by user".to_string());
        });
        let mut lines = lines;
        lines.push("build cancelled by user".to_string());
        return Ok(BuildRunView {
            path,
            task_id,
            phase: "cancelled".to_string(),
            success: false,
            artifact: None,
            artifact_files: Vec::new(),
            lines,
            dropped: log.dropped(),
        });
    };

    let success = status.success();
    // Resolve the real artifact instead of a placeholder: a build that
    // succeeds without an APK must not claim an installable file exists.
    let resolved = if success {
        resolve_apks(&root).unwrap_or(None)
    } else {
        None
    };
    let (artifact, artifact_files) = match &resolved {
        Some(artifact) => (
            Some(artifact.primary().to_string_lossy().to_string()),
            artifact
                .files
                .iter()
                .map(|file| file.to_string_lossy().to_string())
                .collect(),
        ),
        None => (None, Vec::new()),
    };
    let mut lines = lines;
    if success && artifact.is_none() {
        lines.push(
            "build succeeded but no APK was found under build/outputs/apk; nothing to install"
                .to_string(),
        );
    }
    // Finalize the task view so get_task reflects the outcome and artifact.
    {
        let artifact_for_task = artifact.clone();
        let bytes = artifact_for_task
            .as_ref()
            .and_then(|path| std::fs::metadata(path).ok())
            .map(|meta| meta.len());
        update_build_task(&task_id, |task| {
            task.status = if success { "done" } else { "failed" }.to_string();
            task.detail = Some(format!("{} · {}", task_label(&build_task), path));
            task.path = artifact_for_task;
            task.bytes = bytes;
        });
    }
    Ok(BuildRunView {
        path,
        task_id,
        phase: if success { "completed" } else { "failed" }.to_string(),
        success,
        artifact,
        artifact_files,
        lines,
        dropped: log.dropped(),
    })
}

/// Cancel the in-flight build, killing only our own process tree.
///
/// The tracked child was spawned by this module; `taskkill /T` (Windows) or a
/// process-group kill terminates the wrapper **and** the Gradle/Java it started.
/// Nothing outside that tree is touched, so a Gradle daemon shared with an IDE
/// or the user's own build survives.
#[tauri::command]
pub fn device_console_cancel_build() -> Result<bool, String> {
    Ok(kill_active_build()?.is_some())
}

/// Cancel a build task by id (MCP `cancel_task` path). Triggers the shared
/// process-tree kill; the build command observes the exit and marks the task
/// cancelled, so this returns the current view (which may still read `running`
/// for a beat until the waiter reaps the process).
pub(crate) fn cancel_build_task(task_id: &str) -> Result<TaskView, String> {
    let view = get_build_task(task_id)?;
    if view.status == "running" {
        let killed = kill_active_build()?;
        if killed.as_deref() != Some(task_id) {
            return Err(format!(
                "task {task_id} is not the active build; it cannot be cancelled"
            ));
        }
    }
    get_build_task(task_id)
}

/// Install the build's APK set onto a specific device.
///
/// The serial is required: installing to "whatever is connected" is how the
/// wrong device gets modified. Split APKs are installed with `install-multiple`
/// so the set lands atomically.
#[tauri::command]
pub fn device_console_install_build(
    project: String,
    serial: String,
    artifact: Option<String>,
) -> Result<InstallView, String> {
    if serial.trim().is_empty() {
        return Err("serial is required".to_string());
    }
    let root = PathBuf::from(&project);
    let files: Vec<PathBuf> = match artifact {
        Some(path) if !path.trim().is_empty() => vec![PathBuf::from(path)],
        _ => {
            let resolved = resolve_apks(&root)?.ok_or_else(|| {
                "no APK found under build/outputs/apk; build the project first".to_string()
            })?;
            resolved.files
        }
    };
    for file in &files {
        if !file.is_file() {
            return Err(format!("artifact not found: {}", file.display()));
        }
    }

    let mut command = crate::app_control::adb_command();
    command.args(["-s", &serial]);
    if files.len() > 1 {
        command.arg("install-multiple");
    } else {
        command.arg("install");
    }
    command.arg("-r");
    for file in &files {
        command.arg(file);
    }
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    let output = command
        .output()
        .map_err(|error| format!("failed to run adb install: {error}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let combined = format!("{stdout}\n{stderr}");
    let success = output.status.success() && combined.contains("Success");
    Ok(InstallView {
        serial,
        success,
        split: files.len() > 1,
        files: files
            .iter()
            .map(|file| file.to_string_lossy().to_string())
            .collect(),
        output: combined.trim().to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_requires_an_explicit_serial() {
        // Empty serial must fail before any adb call: installing to "whatever
        // is connected" can modify the wrong device.
        let error = device_console_install_build("C:/nope".into(), "  ".into(), None)
            .expect_err("blank serial must be rejected");
        assert!(error.contains("serial is required"));
    }

    #[test]
    fn install_with_missing_explicit_artifact_fails() {
        let error = device_console_install_build(
            "C:/nope".into(),
            "SERIAL".into(),
            Some("C:/nope/app-debug.apk".into()),
        )
        .expect_err("missing artifact must fail");
        assert!(error.contains("artifact not found"));
    }

    #[test]
    fn install_with_no_apk_under_project_reports_clear_error() {
        let dir = std::env::temp_dir().join(format!("slate-nobuild-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let error = device_console_install_build(
            dir.to_string_lossy().to_string(),
            "SERIAL".into(),
            None,
        )
        .expect_err("no apk must fail");
        assert!(error.contains("no APK found"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cancel_with_no_active_build_is_a_noop() {
        // Nothing was started, so cancellation must report "nothing to cancel"
        // rather than killing an unrelated process.
        if let Ok(mut guard) = active_build().lock() {
            guard.take();
        }
        let cancelled = device_console_cancel_build().expect("cancel");
        assert!(!cancelled, "no build was running, so nothing should be cancelled");
    }

    fn build_view(task_id: &str, status: &str) -> TaskView {
        TaskView {
            task_id: task_id.to_string(),
            kind: "build".to_string(),
            status: status.to_string(),
            detail: None,
            path: None,
            bytes: None,
        }
    }

    #[test]
    fn build_task_insert_and_get_round_trip() {
        insert_build_task(build_view("build-test-roundtrip", "done"));
        let view = get_build_task("build-test-roundtrip").expect("task exists");
        assert_eq!(view.kind, "build");
        assert_eq!(view.status, "done");
    }

    #[test]
    fn get_unknown_build_task_errors() {
        let error = get_build_task("build-does-not-exist").expect_err("unknown task");
        assert!(error.contains("unknown task"));
    }

    #[test]
    fn terminal_build_tasks_are_evicted_past_the_cap() {
        for i in 0..(MAX_BUILD_TASKS + 10) {
            insert_build_task(build_view(&format!("build-evict-{i:03}"), "done"));
        }
        let map = build_tasks().lock().expect("lock");
        let terminal = map.values().filter(|task| task.status != "running").count();
        assert!(terminal <= MAX_BUILD_TASKS, "terminal tasks must be bounded");
        // Oldest (lexicographically smallest ids) are evicted first.
        assert!(map.contains_key(&format!("build-evict-{:03}", MAX_BUILD_TASKS + 9)));
    }

    #[test]
    fn cancel_terminal_build_task_returns_view_without_killing() {
        insert_build_task(build_view("build-test-terminal", "done"));
        // A terminal task is not the active build; cancel must not touch any
        // process and just returns the stored view.
        let view = cancel_build_task("build-test-terminal").expect("cancel terminal");
        assert_eq!(view.status, "done");
    }
}
