use serde::{Deserialize, Serialize};
use std::{fs, path::Path, path::PathBuf, sync::Mutex};
use tauri::{AppHandle, Manager};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ProfileScope {
    #[default]
    Physical,
    Emulator,
}

impl ProfileScope {
    fn for_serial(serial: Option<&str>) -> Self {
        if serial.and_then(crate::avd_manager::emulator_port).is_some() {
            Self::Emulator
        } else {
            Self::Physical
        }
    }

    fn file_name(self) -> &'static str {
        match self {
            Self::Physical => "mirror-video.json",
            Self::Emulator => "mirror-video-emulator.json",
        }
    }
}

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

fn config_path(app: &AppHandle, scope: ProfileScope) -> Result<PathBuf, String> {
    app.path()
        .app_config_dir()
        .map(|dir| dir.join(scope.file_name()))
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

fn resolve_scoped_profile(
    path: Option<&Path>,
    scope: ProfileScope,
    read: impl FnMut(&str) -> Option<String>,
) -> VideoProfileView {
    match path.map_or(Ok(None), saved_profile) {
        Ok(Some(profile)) => VideoProfileView {
            profile,
            persisted: true,
            warning: None,
        },
        result => VideoProfileView {
            profile: match scope {
                ProfileScope::Physical => VideoProfile::from_environment(read),
                ProfileScope::Emulator => VideoProfile {
                    max_size: 960,
                    max_fps: 60.0,
                    bit_rate: 8_000_000,
                },
            },
            persisted: false,
            warning: result.err(),
        },
    }
}

pub(crate) fn effective_video_profile(app: &AppHandle, serial: Option<&str>) -> VideoProfile {
    read_profile(app, ProfileScope::for_serial(serial)).profile
}

fn read_profile(app: &AppHandle, scope: ProfileScope) -> VideoProfileView {
    let path = config_path(app, scope);
    let mut view =
        resolve_scoped_profile(path.as_deref().ok(), scope, |name| std::env::var(name).ok());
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
pub(crate) fn device_console_get_video_profile(
    app: AppHandle,
    scope: Option<ProfileScope>,
) -> VideoProfileView {
    read_profile(&app, scope.unwrap_or_default())
}

#[tauri::command]
pub(crate) fn device_console_set_video_profile(
    app: AppHandle,
    profile: VideoProfile,
    scope: Option<ProfileScope>,
) -> Result<(), String> {
    save_profile(&config_path(&app, scope.unwrap_or_default())?, profile)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve_profile(
        path: Option<&Path>,
        read: impl FnMut(&str) -> Option<String>,
    ) -> VideoProfileView {
        resolve_scoped_profile(path, ProfileScope::Physical, read)
    }

    #[test]
    fn emulator_profile_is_lower_load_and_does_not_inherit_phone_environment() {
        let phone_env = |name: &str| (name == "SLATE_MAX_SIZE").then(|| "1600".into());
        let emulator = ProfileScope::for_serial(Some("emulator-5556"));
        assert_eq!(emulator, ProfileScope::Emulator);
        assert_eq!(
            resolve_scoped_profile(None, emulator, phone_env)
                .profile
                .scrcpy_options(),
            "video_bit_rate=8000000 max_size=960 max_fps=60"
        );
        for serial in [
            None,
            Some("physical-phone"),
            Some("192.168.0.2:5555"),
            Some("emulator-99999"),
        ] {
            let scope = ProfileScope::for_serial(serial);
            assert_eq!(scope, ProfileScope::Physical);
            assert_eq!(
                resolve_scoped_profile(None, scope, phone_env)
                    .profile
                    .max_size,
                1600
            );
        }
        assert_ne!(emulator.file_name(), ProfileScope::Physical.file_name());
        assert_eq!(ProfileScope::Physical.file_name(), "mirror-video.json");
    }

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
        let path = dir.join(ProfileScope::Physical.file_name());
        let emulator_path = dir.join(ProfileScope::Emulator.file_name());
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
        let emulator = VideoProfile {
            max_size: 768,
            max_fps: 30.0,
            bit_rate: 5_000_000,
        };
        save_profile(&emulator_path, emulator).unwrap();
        let saved_emulator =
            resolve_scoped_profile(Some(&emulator_path), ProfileScope::Emulator, fallback);
        assert!(saved_emulator.persisted);
        assert_eq!(saved_emulator.profile, emulator);
        assert_eq!(resolve_profile(Some(&path), fallback).profile, high);
        fs::write(&path, b"{ incomplete").unwrap();
        let invalid = resolve_profile(Some(&path), fallback);
        assert!(!invalid.persisted && invalid.warning.is_some());
        assert_eq!(invalid.profile.max_fps, 60.0);
        fs::remove_file(path).unwrap();
        fs::remove_file(emulator_path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
