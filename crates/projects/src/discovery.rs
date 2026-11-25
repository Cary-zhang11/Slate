use std::path::Path;

use crate::project::{ProjectKind, ProjectRef};

/// Statically inspect a project directory without executing any script.
///
/// Only marker files are checked (`gradlew` / `gradlew.bat` for Gradle,
/// `*.xcodeproj` / `*.xcworkspace` for Xcode). The returned ProjectRef is
/// always untrusted: the caller must obtain explicit user trust before any
/// build command runs.
pub fn inspect_project(path: &str) -> Result<ProjectRef, String> {
    let root = Path::new(path);
    if !root.is_dir() {
        return Err("project path is not a directory".to_string());
    }
    let has_gradlew = root.join("gradlew").is_file() || root.join("gradlew.bat").is_file();
    let has_gradle = root.join("build.gradle").is_file() || root.join("build.gradle.kts").is_file();
    if has_gradlew && has_gradle {
        return ProjectRef::new(ProjectKind::Gradle, path, false).map_err(|e| e.to_string());
    }
    let has_xcode = std::fs::read_dir(root)
        .map(|entries| {
            entries.filter_map(Result::ok).any(|entry| {
                let name = entry.file_name().to_string_lossy().to_string();
                name.ends_with(".xcodeproj") || name.ends_with(".xcworkspace")
            })
        })
        .unwrap_or(false);
    if has_xcode {
        return ProjectRef::new(ProjectKind::Xcode, path, false).map_err(|e| e.to_string());
    }
    Err("no supported Gradle or Xcode project markers found".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_missing_directory() {
        assert!(inspect_project("C:\\definitely\\not\\a\\project\\slate").is_err());
    }

    #[test]
    fn recognizes_gradle_markers_and_stays_untrusted() {
        let dir = std::env::temp_dir().join("slate-project-discovery-test");
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join("gradlew.bat"), "");
        let _ = std::fs::write(dir.join("build.gradle"), "");
        let project = inspect_project(dir.to_str().expect("utf8")).expect("gradle project");
        assert_eq!(project.kind(), ProjectKind::Gradle);
        assert!(project.build_tasks().is_err(), "must stay untrusted");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
