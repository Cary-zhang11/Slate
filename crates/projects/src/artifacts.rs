//! Precise build-artifact resolution.
//!
//! Gradle writes its APK somewhere under `<module>/build/outputs/apk/<variant>/`,
//! and the module is not always `app`. Guessing a hard-coded path produced a
//! placeholder string that could not be installed. This module resolves the
//! real file(s) by scanning build output directories and picking the newest
//! matching artifact, so "build succeeded → install this" is a verified fact
//! rather than an assumption.
//!
//! Split APKs (App Bundle style installs) yield several files; they are
//! returned together and must be installed as one set.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Directory names Gradle uses for build output, relative to a module root.
const APK_OUTPUT_DIR: &str = "build/outputs/apk";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedArtifact {
    /// APK files to install, newest-variant first, `base`/`universal` leading.
    pub files: Vec<PathBuf>,
    /// Variant directory name the files came from (e.g. `debug`).
    pub variant: String,
    /// True when more than one file must be installed together.
    pub split: bool,
}

impl ResolvedArtifact {
    pub fn primary(&self) -> &PathBuf {
        // `files` is never empty by construction.
        &self.files[0]
    }
}

fn modified(path: &Path) -> SystemTime {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH)
}

/// Collect `.apk` files directly inside `dir`.
fn apks_in(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("apk"))
        })
        .collect()
}

/// Rank APKs so the install set leads with a base/universal package and the
/// rest follow deterministically.
fn rank(files: &mut [PathBuf]) {
    files.sort_by_key(|path| {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let base_rank = if name.contains("universal") {
            0
        } else if name.contains("base") {
            1
        } else if name.contains("split") {
            2
        } else {
            1
        };
        (base_rank, name)
    });
}

/// Resolve the newest installable APK set for a Gradle project rooted at
/// `root`. Scans `root` and its immediate child modules (Gradle multi-module
/// layouts), preferring the most recently modified variant.
///
/// Returns `Ok(None)` when the build produced no APK at all — the caller must
/// report that instead of pretending an artifact exists.
pub fn resolve_apks(root: &Path) -> Result<Option<ResolvedArtifact>, String> {
    if !root.is_dir() {
        return Err(format!("project root not found: {}", root.display()));
    }

    // Candidate module roots: the project itself and each immediate child.
    let mut modules: Vec<PathBuf> = vec![root.to_path_buf()];
    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            if path.is_dir() && path.join("build").is_dir() {
                modules.push(path);
            }
        }
    }

    let mut best: Option<(SystemTime, ResolvedArtifact)> = None;
    for module in modules {
        let apk_root = module.join(APK_OUTPUT_DIR);
        let Ok(variants) = std::fs::read_dir(&apk_root) else {
            continue;
        };
        for variant in variants.filter_map(Result::ok) {
            let variant_dir = variant.path();
            if !variant_dir.is_dir() {
                continue;
            }
            let mut files = apks_in(&variant_dir);
            // Split APKs sometimes live one level deeper. Only scan
            // subdirectories that contain apks; single-apk variants win ties.
            if !files.is_empty() {
                rank(&mut files);
                let newest = files.iter().map(|p| modified(p)).max().unwrap_or(SystemTime::UNIX_EPOCH);
                if best.as_ref().is_none_or(|(time, _)| newest > *time) {
                    best = Some((
                        newest,
                        ResolvedArtifact {
                            split: files.len() > 1,
                            files,
                            variant: variant_dir
                                .file_name()
                                .and_then(|name| name.to_str())
                                .unwrap_or("unknown")
                                .to_string(),
                        },
                    ));
                }
            }
            // Deep split-apk layouts (`<variant>/<density>/x.apk`).
            let Ok(subdirs) = std::fs::read_dir(&variant_dir) else {
                continue;
            };
            for sub in subdirs.filter_map(Result::ok) {
                if !sub.path().is_dir() {
                    continue;
                }
                let mut nested = apks_in(&sub.path());
                if nested.is_empty() {
                    continue;
                }
                rank(&mut nested);
                let newest = nested
                    .iter()
                    .map(|p| modified(p))
                    .max()
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                if best.as_ref().is_none_or(|(time, _)| newest > *time) {
                    best = Some((
                        newest,
                        ResolvedArtifact {
                            split: nested.len() > 1,
                            files: nested,
                            variant: variant_dir
                                .file_name()
                                .and_then(|name| name.to_str())
                                .unwrap_or("unknown")
                                .to_string(),
                        },
                    ));
                }
            }
        }
    }
    Ok(best.map(|(_, artifact)| artifact))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_root(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "slate-artifact-test-{}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp root");
        dir
    }

    fn touch(path: &Path, bytes: &[u8]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parents");
        }
        fs::write(path, bytes).expect("write file");
    }

    #[test]
    fn resolves_app_module_debug_apk() {
        let root = temp_root("app-module");
        let apk = root.join("app/build/outputs/apk/debug/app-debug.apk");
        touch(&apk, b"apk");
        let resolved = resolve_apks(&root).expect("resolve").expect("artifact");
        assert_eq!(resolved.variant, "debug");
        assert!(!resolved.split);
        assert_eq!(resolved.primary(), &apk);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn resolves_non_standard_module_name() {
        // The module is not always `app` — a hard-coded path would miss this.
        let root = temp_root("custom-module");
        let apk = root.join("mobile/build/outputs/apk/release/mobile-release.apk");
        touch(&apk, b"apk");
        let resolved = resolve_apks(&root).expect("resolve").expect("artifact");
        assert_eq!(resolved.primary(), &apk);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn split_apks_are_returned_together_with_base_first() {
        let root = temp_root("split");
        let base = root.join("app/build/outputs/apk/debug/split-app-base.apk");
        let config = root.join("app/build/outputs/apk/debug/split-app-xhdpi.apk");
        touch(&base, b"base");
        touch(&config, b"config");
        let resolved = resolve_apks(&root).expect("resolve").expect("artifact");
        assert!(resolved.split);
        assert_eq!(resolved.files.len(), 2);
        assert!(resolved.primary().to_string_lossy().contains("base"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn no_apk_reports_none_instead_of_a_fake_path() {
        let root = temp_root("empty");
        fs::create_dir_all(root.join("app/build/outputs/apk/debug")).expect("dirs");
        assert_eq!(resolve_apks(&root).expect("resolve"), None);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_root_is_an_error() {
        let missing = std::env::temp_dir().join("slate-artifact-does-not-exist");
        let _ = fs::remove_dir_all(&missing);
        assert!(resolve_apks(&missing).is_err());
    }

    #[test]
    fn newest_variant_wins() {
        let root = temp_root("newest");
        let debug = root.join("app/build/outputs/apk/debug/app-debug.apk");
        let release = root.join("app/build/outputs/apk/release/app-release.apk");
        touch(&debug, b"old");
        // Ensure a distinguishable mtime for the release variant.
        std::thread::sleep(std::time::Duration::from_millis(20));
        touch(&release, b"new");
        let resolved = resolve_apks(&root).expect("resolve").expect("artifact");
        assert_eq!(resolved.variant, "release");
        let _ = fs::remove_dir_all(&root);
    }
}
