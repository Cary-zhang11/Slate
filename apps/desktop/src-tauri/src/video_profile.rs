use serde::{Deserialize, Serialize};
use std::{fs, path::Path, path::PathBuf, sync::Mutex};
use tauri::{AppHandle, Manager};

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VideoProfile {
    pub(crate) max_size: u32,
    pub(crate) max_fps: f32,
    pub(crate) bit_rate: u32,
}

impl Default for VideoProfile {
    fn default() -> Self {
        Self {
            max_size: 1280,
            max_fps: 90.0,
            bit_rate: 16_000_000,
        }
    }
}

impl VideoProfile {
    fn valid_size(value: u32) -> bool {
        value == 0 || (256..=4096).contains(&value)
    }

    fn valid_fps(value: f32) -> bool {
        (0.0..=240.0).contains(&value)
    }

    fn valid_bit_rate(value: u32) -> bool {
        (1_000_000..=100_000_000).contains(&value)
    }

    fn validate(self) -> Result<Self, String> {
        if !Self::valid_size(self.max_size) {
            return Err("投屏长边须为 256–4096 px，或 0（不限）".into());
        }
        if !Self::valid_fps(self.max_fps) {
            return Err("帧率上限须为 0–240 FPS（0 为不限）".into());
        }
        if !Self::valid_bit_rate(self.bit_rate) {
            return Err("码率须为 1–100 Mbps".into());
        }
        Ok(self)
    }

    fn from_environment(mut read: impl FnMut(&str) -> Option<String>) -> Self {
        let defaults = Self::default();
        let max_fps = read("SLATE_MAX_FPS")
            .and_then(|value| value.parse().ok())
            .filter(|value| Self::valid_fps(*value))
            .unwrap_or(defaults.max_fps);
        let mut read_cap = |name, validate: fn(u32) -> bool, default| {
            read(name)
                .and_then(|value| value.parse().ok())
                .filter(|value| validate(*value))
                .unwrap_or(default)
        };
        Self {
            max_size: read_cap("SLATE_MAX_SIZE", Self::valid_size, defaults.max_size),
            max_fps,
            bit_rate: read_cap("SLATE_BIT_RATE", Self::valid_bit_rate, defaults.bit_rate),
        }
    }

    #[cfg(any(windows, test))]
    pub(crate) fn scrcpy_options(self) -> String {
        format!(
            "video_bit_rate={} max_size={} max_fps={}",
            self.bit_rate, self.max_size, self.max_fps
        )
    }
}

fn config_path(app: &AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_config_dir()
        .map(|dir| dir.join("mirror-video.json"))
        .map_err(|error| format!("找不到本地配置目录：{error}"))
}

fn saved_profile(path: &Path) -> Result<Option<VideoProfile>, String> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("无法读取已保存的投屏画质：{error}")),
    };
    let profile: VideoProfile =
        serde_json::from_slice(&bytes).map_err(|error| format!("投屏画质文件格式无效：{error}"))?;
    profile.validate().map(Some)
}

#[derive(Serialize)]
pub(crate) struct VideoProfileView {
    #[serde(flatten)]
    profile: VideoProfile,
    persisted: bool,
    warning: Option<String>,
}

fn resolve_profile(
    path: Option<&Path>,
    read: impl FnMut(&str) -> Option<String>,
) -> VideoProfileView {
    match path.map_or(Ok(None), saved_profile) {
        Ok(Some(profile)) => VideoProfileView {
            profile,
            persisted: true,
            warning: None,
        },
        result => VideoProfileView {
            profile: VideoProfile::from_environment(read),
            persisted: false,
            warning: result.err(),
        },
    }
}

pub(crate) fn effective_video_profile(app: &AppHandle) -> VideoProfile {
    read_profile(app).profile
}

fn read_profile(app: &AppHandle) -> VideoProfileView {
    let path = config_path(app);
    let mut view = resolve_profile(path.as_deref().ok(), |name| std::env::var(name).ok());
    if let Err(error) = path {
        view.warning = Some(error);
    }
    view
}

fn save_profile(path: &Path, profile: VideoProfile) -> Result<(), String> {
    let profile = profile.validate()?;
    let payload = serde_json::to_vec(&profile).map_err(|error| error.to_string())?;
    static WRITER: Mutex<()> = Mutex::new(());
    let _writer = WRITER.lock().map_err(|_| "投屏画质配置写入不可用")?;
    let parent = path.parent().ok_or("找不到投屏画质配置目录")?;
    fs::create_dir_all(parent).map_err(|error| format!("无法创建配置目录：{error}"))?;
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let result = fs::write(&tmp, payload).and_then(|()| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map_err(|error| format!("无法保存投屏画质：{error}"))
}

#[tauri::command]
pub(crate) fn device_console_get_video_profile(app: AppHandle) -> VideoProfileView {
    read_profile(&app)
}

#[tauri::command]
pub(crate) fn device_console_set_video_profile(
    app: AppHandle,
    profile: VideoProfile,
) -> Result<(), String> {
    save_profile(&config_path(&app)?, profile)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_original_encoder_and_invalid_environment_fields_fall_back() {
        assert_eq!(
            resolve_profile(None, |_| None).profile.scrcpy_options(),
            "video_bit_rate=16000000 max_size=1280 max_fps=90"
        );
        let profile = resolve_profile(None, |name| match name {
            "SLATE_MAX_SIZE" => Some("1600".into()),
            "SLATE_MAX_FPS" => Some("400".into()),
            "SLATE_BIT_RATE" => Some("invalid extra arguments".into()),
            _ => None,
        });
        assert_eq!(
            profile.profile,
            VideoProfile {
                max_size: 1600,
                ..VideoProfile::default()
            }
        );
    }

    #[test]
    fn fractional_frame_rate_environment_remains_usable() {
        let profile = resolve_profile(None, |name| {
            (name == "SLATE_MAX_FPS").then(|| "59.94".into())
        });
        assert_eq!(
            profile.profile.scrcpy_options(),
            "video_bit_rate=16000000 max_size=1280 max_fps=59.94"
        );
    }

    #[test]
    fn save_replaces_the_previous_profile_and_a_rejected_write_keeps_it() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "slate-video-profile-{}-{stamp}",
            std::process::id()
        ));
        let path = dir.join("mirror-video.json");
        let fallback = |name: &str| (name == "SLATE_MAX_FPS").then(|| "60".into());
        let absent = resolve_profile(Some(&path), fallback);
        assert!(!absent.persisted && absent.warning.is_none());
        assert_eq!(absent.profile.max_fps, 60.0);
        save_profile(&path, VideoProfile::default()).unwrap();
        let high = VideoProfile {
            max_size: 1600,
            max_fps: 90.0,
            bit_rate: 20_000_000,
        };
        save_profile(&path, high).unwrap();
        let saved = resolve_profile(Some(&path), fallback);
        assert!(saved.persisted && saved.warning.is_none());
        assert_eq!(saved.profile, high);
        assert!(save_profile(
            &path,
            VideoProfile {
                bit_rate: 0,
                ..high
            }
        )
        .is_err());
        assert_eq!(resolve_profile(Some(&path), fallback).profile, high);
        fs::write(&path, b"{ incomplete").unwrap();
        let invalid = resolve_profile(Some(&path), fallback);
        assert!(!invalid.persisted && invalid.warning.is_some());
        assert_eq!(invalid.profile.max_fps, 60.0);
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
