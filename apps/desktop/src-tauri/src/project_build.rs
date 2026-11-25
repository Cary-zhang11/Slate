use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
#[cfg(windows)]
use std::os::windows::process::CommandExt;

use device_console_projects::discovery::inspect_project;
use device_console_projects::project::{BuildTask, ProjectKind};
use device_console_projects::runner::BoundedBuildLog;
use serde::Serialize;

const LOG_CAPACITY: usize = 500;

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
    pub phase: String,
    pub success: bool,
    pub artifact: Option<String>,
    pub lines: Vec<String>,
    pub dropped: u64,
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
pub fn device_console_build_project(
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

    let root = Path::new(&path);
    let wrapper: PathBuf = if cfg!(windows) {
        root.join("gradlew.bat")
    } else {
        root.join("gradlew")
    };
    if !wrapper.is_file() {
        return Err("gradle wrapper not found".to_string());
    }

    let mut command = Command::new(&wrapper);
    command
        .current_dir(root)
        .arg(task_label(&build_task))
        .arg("--no-daemon")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);

    let output = command
        .output()
        .map_err(|error| format!("failed to start gradle: {error}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let mut log = BoundedBuildLog::new(LOG_CAPACITY).expect("static capacity");
    for line in stdout.lines().chain(stderr.lines()) {
        log.push(line);
    }
    let lines: Vec<String> = log.entries().map(str::to_string).collect();
    let success = output.status.success();
    let artifact = if success {
        Some(format!("{} ({} , verify paths before install)", path, task))
    } else {
        None
    };
    Ok(BuildRunView {
        path,
        phase: if success { "completed" } else { "failed" }.to_string(),
        success,
        artifact,
        lines,
        dropped: log.dropped(),
    })
}
