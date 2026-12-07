//! Executable discovery shared by on-demand recording and the legacy Windows embed.
use std::{env, path::PathBuf};

pub(crate) fn scrcpy_exe() -> Result<PathBuf, String> {
    if let Some(path) = env::var_os("DEVICE_CONSOLE_SCRCPY") {
        let path = PathBuf::from(path);
        return is_executable(&path)
            .then_some(path)
            .ok_or_else(|| "DEVICE_CONSOLE_SCRCPY does not point to an executable file".to_owned());
    }

    #[cfg(windows)]
    {
        // Developer fallback only; retain lookup both from the working directory
        // and above the binary, because Tauri dev can be launched from apps/desktop.
        const RELATIVE: &str = "evidence/local/scrcpy-v5.0.1/unpacked/scrcpy-win64-v5.0.1/scrcpy.exe";
        let candidate = PathBuf::from(RELATIVE);
        if is_executable(&candidate) {
            return Ok(candidate);
        }
        if let Ok(exe) = env::current_exe() {
            if let Some(found) = exe
                .parent()
                .into_iter()
                .flat_map(|dir| dir.ancestors().take(6))
                .map(|dir| dir.join(RELATIVE))
                .find(|path| is_executable(path))
            {
                return Ok(found);
            }
        }
    }
    #[cfg(not(windows))]
    if let Some(path) = env::var_os("PATH") {
        if let Some(found) = env::split_paths(&path)
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join("scrcpy"))
            .find(|path| is_executable(path))
        {
            return Ok(found);
        }
    }

    Err("scrcpy executable not found; set DEVICE_CONSOLE_SCRCPY".to_owned())
}

fn is_executable(path: &std::path::Path) -> bool {
    let Ok(metadata) = path.metadata() else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o111 == 0 {
            return false;
        }
    }
    metadata.is_file()
}
