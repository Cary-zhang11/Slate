//! On-demand device screen recording.
//!
//! Primary channel: `adb shell screenrecord` (device-side encoder). Fallback
//! channel: the bundled scrcpy with `--record`, used when the OEM image lacks
//! the `screenrecord` binary (the HONOR NTH-AN00 test device is such a case).
//! Both channels are bounded by a time limit so a stalled session cannot
//! occupy the device indefinitely.
//!
//! Direction changes: a rotation mid-recording produces a stream the mp4
//! muxer cannot carry cleanly (players show a stretched or partly black
//! frame), so long recordings are **segmented** — each segment covers one
//! orientation and the caller plays them in order. The live orientation is
//! sampled between segments rather than inside one.
//!
//! Interrupted sessions: a full host disk or an unplugged device must end the
//! recording with an accurate reason. Each segment is verified by size and
//! muxer header, and the failure is attributed to disk-full vs. device-gone vs.
//! encoder failure instead of a generic "recording failed".

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
#[cfg(windows)]
use std::os::windows::process::CommandExt;

use serde::Serialize;
use tauri::Manager;

const MAX_SECONDS: u64 = 180;
const REMOTE_PATH: &str = "/sdcard/slate-recording.mp4";
/// scrcpy needs a few seconds of startup before the first frame reaches the
/// mp4 muxer; a shorter limit records zero frames and yields an empty file.
const SCRCPY_MIN_SECONDS: u64 = 5;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingView {
    pub path: String,
    pub bytes: u64,
    pub seconds: u64,
    /// `screenrecord` (device-side) or `scrcpy` (host-side fallback).
    pub channel: String,
    /// Every segment produced by this recording, in playback order. A single
    /// element means the orientation never changed; more than one means the
    /// session was split at orientation boundaries.
    pub segments: Vec<RecordingSegment>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RecordingSegment {
    pub path: String,
    pub bytes: u64,
    pub seconds: u64,
    /// `landscape` / `portrait` as observed when the segment started.
    pub orientation: String,
    /// 离线品控结果（MP4 box 解析）。`None` = 解析失败，仅说明探针
    /// 不认识这个文件，不代表录制内容不可用。
    pub probe: Option<RecordingProbe>,
}

/// Offline QC of a finished recording: the MP4 box header fields that tell
/// whether the take is actually playable, without needing ffprobe on the
/// host. Duration comes from `mvhd`, geometry from the video track's `tkhd`
/// (16.16 fixed point), codec from `stsd`, frame count from `stsz`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RecordingProbe {
    pub brand: String,
    pub duration_ms: u64,
    pub width: u32,
    pub height: u32,
    pub codec: String,
    pub frames: u32,
}

struct BoxView<'a> {
    kind: [u8; 4],
    payload: &'a [u8],
}

/// Iterate ISO-BMFF boxes. Stops at the first malformed header instead of
/// erroring so a truncated tail does not hide the boxes already read.
fn mp4_children(mut data: &[u8]) -> Vec<BoxView<'_>> {
    let mut out = Vec::new();
    while data.len() >= 8 {
        let size32 = u32::from_be_bytes([data[0], data[1], data[2], data[3]]) as usize;
        let kind = [data[4], data[5], data[6], data[7]];
        let (header, size) = match size32 {
            1 => {
                if data.len() < 16 {
                    break;
                }
                let large = u64::from_be_bytes(data[8..16].try_into().unwrap()) as usize;
                (16, large)
            }
            0 => (8, data.len()),
            s => (8, s),
        };
        if size < header || size > data.len() {
            break;
        }
        out.push(BoxView {
            kind,
            payload: &data[header..size],
        });
        data = &data[size..];
    }
    out
}

fn find_box<'a>(boxes: &[BoxView<'a>], kind: &[u8; 4]) -> Option<&'a [u8]> {
    boxes
        .iter()
        .find(|b| &b.kind == kind)
        .map(|b| b.payload)
}

fn be_u32(data: &[u8], offset: usize) -> Option<u32> {
    data.get(offset..offset + 4)
        .map(|s| u32::from_be_bytes(s.try_into().unwrap()))
}

/// Parse the QC fields out of a finished mp4. Pure box-header reading: no
/// frame data is touched, so this is safe on large files.
pub(crate) fn probe_mp4(path: &Path) -> Result<RecordingProbe, String> {
    let data = fs::read(path).map_err(|e| format!("read recording: {e}"))?;
    let top = mp4_children(&data);
    let ftyp = find_box(&top, b"ftyp").ok_or("missing ftyp box")?;
    let brand = String::from_utf8_lossy(ftyp.get(..4).unwrap_or(b"????")).to_string();
    let moov = find_box(&top, b"moov").ok_or("missing moov box")?;
    let moov_children = mp4_children(moov);

    // mvhd: version 0 → timescale@12 duration@16; version 1 → 20/24(u64).
    let mvhd = find_box(&moov_children, b"mvhd").ok_or("missing mvhd box")?;
    let duration_ms = match mvhd.first().copied() {
        Some(1) => {
            let timescale = be_u32(mvhd, 20).ok_or("mvhd timescale missing")? as u64;
            let duration = mvhd
                .get(24..32)
                .map(|s| u64::from_be_bytes(s.try_into().unwrap()))
                .ok_or("mvhd duration missing")?;
            if timescale == 0 {
                return Err("mvhd timescale is zero".to_string());
            }
            duration * 1000 / timescale
        }
        _ => {
            let timescale = be_u32(mvhd, 12).ok_or("mvhd timescale missing")? as u64;
            let duration = be_u32(mvhd, 16).ok_or("mvhd duration missing")? as u64;
            if timescale == 0 {
                return Err("mvhd timescale is zero".to_string());
            }
            duration * 1000 / timescale
        }
    };

    // The video track: trak → mdia(hdlr='vide'), geometry in tkhd, codec in
    // stsd, frame count in stsz.
    for trak in moov_children.iter().filter(|b| &b.kind == b"trak") {
        let trak_children = mp4_children(trak.payload);
        let Some(mdia) = find_box(&trak_children, b"mdia") else {
            continue;
        };
        let mdia_children = mp4_children(mdia);
        let Some(hdlr) = find_box(&mdia_children, b"hdlr") else {
            continue;
        };
        if hdlr.get(8..12) != Some(b"vide") {
            continue;
        }
        let tkhd = find_box(&trak_children, b"tkhd").ok_or("missing tkhd box")?;
        // tkhd v0 geometry @76/80, v1 @88/92 (16.16 fixed point).
        let geometry_at = match tkhd.first().copied() {
            Some(1) => 88,
            _ => 76,
        };
        let width = be_u32(tkhd, geometry_at).ok_or("tkhd width missing")? >> 16;
        let height = be_u32(tkhd, geometry_at + 4).ok_or("tkhd height missing")? >> 16;

        let minf = find_box(&mdia_children, b"minf").ok_or("missing minf box")?;
        let stbl = find_box(&mp4_children(minf), b"stbl").ok_or("missing stbl box")?;
        let stbl_children = mp4_children(stbl);
        let stsd = find_box(&stbl_children, b"stsd").ok_or("missing stsd box")?;
        let codec = String::from_utf8_lossy(stsd.get(12..16).unwrap_or(b"????")).to_string();
        let frames = find_box(&stbl_children, b"stsz")
            .and_then(|stsz| be_u32(stsz, 8))
            .unwrap_or(0);

        return Ok(RecordingProbe {
            brand,
            duration_ms,
            width,
            height,
            codec,
            frames,
        });
    }
    Err("no video track found".to_string())
}

/// Attach offline QC to a finished segment. Probe failures surface as
/// `None` — a parser gap must never destroy a good take.
fn probe_segment(mut segment: RecordingSegment) -> RecordingSegment {
    segment.probe = probe_mp4(Path::new(&segment.path)).ok();
    segment
}

/// Why a recording stopped early. Kept explicit so the UI can tell the user
/// "disk is full" instead of a generic failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InterruptReason {
    DiskFull,
    DeviceGone,
}

impl InterruptReason {
    pub fn message(self) -> &'static str {
        match self {
            InterruptReason::DiskFull => "host disk is full; recording segment dropped",
            InterruptReason::DeviceGone => "device disconnected mid-recording",
        }
    }
}

/// Classify a failed segment write / pull. Returns `None` for ordinary
/// encoder errors so they keep their original message.
pub(crate) fn classify_interrupt(message: &str) -> Option<InterruptReason> {
    let lower = message.to_ascii_lowercase();
    // ENOSPC surface on Windows ("not enough space", "No space left on device")
    // and on the adb pull path.
    if lower.contains("no space left")
        || lower.contains("not enough space")
        || lower.contains("disk full")
        || lower.contains("enospc")
    {
        return Some(InterruptReason::DiskFull);
    }
    if lower.contains("device offline")
        || (lower.contains("device") && lower.contains("not found"))
        || lower.contains("no devices")
        || lower.contains("closed")
        || lower.contains("connection reset")
    {
        return Some(InterruptReason::DeviceGone);
    }
    None
}

/// Current screen orientation from the device's display rotation setting.
/// `0`/`2` are portrait, `1`/`3` landscape. An unreadable value is reported as
/// `unknown` so segmentation simply continues instead of failing the take.
fn current_orientation(serial: &str) -> String {
    let output = adb_command()
        .args(["-s", serial, "shell", "dumpsys", "input"])
        .output();
    let Ok(output) = output else {
        return "unknown".to_string();
    };
    let text = String::from_utf8_lossy(&output.stdout);
    for line in text.lines() {
        let line = line.trim();
        // e.g. "SurfaceOrientation: 1" or "orientation=1".
        let value = line
            .strip_prefix("SurfaceOrientation:")
            .or_else(|| line.strip_prefix("orientation="));
        let Some(value) = value else { continue };
        return match value.trim().chars().next() {
            Some('1') | Some('3') => "landscape".to_string(),
            Some('0') | Some('2') => "portrait".to_string(),
            _ => "unknown".to_string(),
        };
    }
    "unknown".to_string()
}

/// Split a requested duration into segments of at most `SEGMENT_SECONDS`, so
/// orientation can be re-checked at each boundary.
const SEGMENT_SECONDS: u64 = 30;

fn segment_plan(total: u64) -> Vec<u64> {
    let mut plan = Vec::new();
    let mut remaining = total.max(1);
    while remaining > 0 {
        let chunk = remaining.min(SEGMENT_SECONDS);
        plan.push(chunk);
        remaining -= chunk;
    }
    plan
}

fn adb_command() -> Command {
    let mut command = Command::new("adb");
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    command
}

fn validate_serial(serial: &str) -> Result<(), String> {
    if serial.trim().is_empty()
        || !serial
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.')
    {
        return Err("invalid serial".to_string());
    }
    Ok(())
}

fn timestamp_name(seconds: u64) -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("recording-{secs}-{seconds}s.mp4")
}

/// Is `screenrecord` on the device PATH? A missing binary yields `false`,
/// while adb transport failures (offline/missing device) surface as errors
/// instead of being misreported as a missing capability.
pub(crate) fn screenrecord_on_path(serial: &str) -> Result<bool, String> {
    let output = adb_command()
        .args(["-s", serial, "shell", "command", "-v", "screenrecord"])
        .output()
        .map_err(|e| format!("probe failed: {e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    if !stdout.lines().next().unwrap_or_default().trim().is_empty() {
        return Ok(true);
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stderr = stderr.trim();
    if stderr.is_empty() {
        return Ok(false);
    }
    Err(format!("probe failed: {stderr}"))
}

/// Report whether recording is possible at all: device-side `screenrecord`, or
/// the host-side scrcpy fallback when the binary is bundled.
#[tauri::command]
pub fn device_console_recording_support(serial: String) -> Result<bool, String> {
    validate_serial(&serial)?;
    if screenrecord_on_path(&serial)? {
        return Ok(true);
    }
    Ok(crate::scrcpy_tools::scrcpy_exe().is_ok())
}

/// Record the device screen for up to `seconds` (bounded to 1..=180) into the
/// app data directory. Synchronous: the Tauri command runs on a worker thread
/// (async command) so the UI stays responsive.
#[tauri::command]
pub async fn device_console_record_screen(
    app: tauri::AppHandle,
    serial: String,
    seconds: u64,
) -> Result<RecordingView, String> {
    validate_serial(&serial)?;
    let seconds = seconds.clamp(1, MAX_SECONDS);
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("app data dir: {e}"))?
        .join("recordings");
    fs::create_dir_all(&dir).map_err(|e| format!("create recordings dir: {e}"))?;

    if !screenrecord_on_path(&serial)? {
        return record_screen_via_scrcpy(&serial, seconds, &dir).await;
    }

    // Primary channel: segmented device-side screenrecord. Orientation is
    // sampled before each segment so a rotation starts a fresh file instead of
    // corrupting one continuous stream.
    let segments = record_segmented_screenrecord(&serial, seconds, &dir).await?;
    let bytes = segments.iter().map(|segment| segment.bytes).sum();
    let first = &segments[0];
    Ok(RecordingView {
        path: first.path.clone(),
        bytes,
        seconds,
        channel: "screenrecord".to_string(),
        segments,
    })
}

/// Record `seconds` in orientation-aligned segments. A segment that fails is
/// attributed to disk-full / device-gone when the transport says so; already
/// captured segments are kept (partial success beats losing the take).
async fn record_segmented_screenrecord(
    serial: &str,
    seconds: u64,
    dir: &Path,
) -> Result<Vec<RecordingSegment>, String> {
    let plan = segment_plan(seconds);
    let mut segments: Vec<RecordingSegment> = Vec::new();

    for chunk in plan {
        // Orientation is sampled between segments; a change simply starts the
        // next file, which is then labelled with its orientation.
        let orientation = {
            let serial = serial.to_string();
            tauri::async_runtime::spawn_blocking(move || current_orientation(&serial))
                .await
                .unwrap_or_else(|_| "unknown".to_string())
        };
        let _ = adb_command()
            .args(["-s", serial, "shell", "rm", "-f", REMOTE_PATH])
            .output();

        let record = tauri::async_runtime::spawn_blocking({
            let serial = serial.to_string();
            move || {
                adb_command()
                    .args([
                        "-s", &serial, "shell", "screenrecord", "--time-limit",
                        &chunk.to_string(), REMOTE_PATH,
                    ])
                    .output()
            }
        })
        .await
        .map_err(|e| format!("record task failed: {e}"))?;

        let record = match record {
            Ok(output) if output.status.success() => output,
            Ok(output) => {
                let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
                if let Some(reason) = classify_interrupt(&stderr) {
                    return finalize_interrupted(segments, reason);
                }
                return Err(format!("screenrecord failed: {stderr}"));
            }
            Err(error) => {
                let message = error.to_string();
                if let Some(reason) = classify_interrupt(&message) {
                    return finalize_interrupted(segments, reason);
                }
                return Err(format!("failed to run screenrecord: {message}"));
            }
        };
        let _ = record;

        // Named after the segment index so the playback order is unambiguous.
        let index = segments.len() + 1;
        let local = dir.join(format!("recording-{index:02}-{}.mp4", timestamp_name(chunk)));
        let pull = adb_command()
            .args(["-s", serial, "pull", REMOTE_PATH, &local.to_string_lossy()])
            .output();
        let pull = match pull {
            Ok(output) if output.status.success() => output,
            Ok(output) => {
                let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
                let _ = fs::remove_file(&local);
                if let Some(reason) = classify_interrupt(&stderr) {
                    return finalize_interrupted(segments, reason);
                }
                return Err(format!("pull recording failed: {stderr}"));
            }
            Err(error) => {
                let message = error.to_string();
                if let Some(reason) = classify_interrupt(&message) {
                    return finalize_interrupted(segments, reason);
                }
                return Err(format!("failed to pull recording: {message}"));
            }
        };
        let _ = pull;

        let bytes = fs::metadata(&local).map(|m| m.len()).unwrap_or(0);
        if bytes == 0 {
            let _ = fs::remove_file(&local);
            // An empty segment with earlier good ones is a truncated tail:
            // keep what we have rather than failing the whole take.
            if segments.is_empty() {
                return Err("recording artifact is empty".to_string());
            }
            continue;
        }
        // Best-effort remote cleanup; failure does not invalidate the artifact.
        let _ = adb_command()
            .args(["-s", serial, "shell", "rm", "-f", REMOTE_PATH])
            .output();

        segments.push(probe_segment(RecordingSegment {
            path: local.to_string_lossy().to_string(),
            bytes,
            seconds: chunk,
            orientation,
            probe: None,
        }));
    }

    if segments.is_empty() {
        return Err("screenrecord produced no segments".to_string());
    }
    Ok(segments)
}

/// Keep captured segments and fail with the interrupt reason. The message
/// names how many segments survived so partial data is not mistaken for loss.
fn finalize_interrupted(
    segments: Vec<RecordingSegment>,
    reason: InterruptReason,
) -> Result<Vec<RecordingSegment>, String> {
    if segments.is_empty() {
        return Err(reason.message().to_string());
    }
    Err(format!(
        "{} ({} segment(s) kept)",
        reason.message(),
        segments.len()
    ))
}

/// Host-side fallback: bundled scrcpy streams and records locally, so no
/// device-side recording binary is required. The mp4 is finalized when scrcpy
/// reaches its `--time-limit`; the process is joined before returning.
async fn record_screen_via_scrcpy(
    serial: &str,
    seconds: u64,
    dir: &Path,
) -> Result<RecordingView, String> {
    let exe = crate::scrcpy_tools::scrcpy_exe().map_err(|e| {
        format!("device lacks screenrecord and the bundled scrcpy is unavailable: {e}")
    })?;
    let seconds = seconds.max(SCRCPY_MIN_SECONDS);
    let local = dir.join(timestamp_name(seconds));
    let record_arg = format!("--record={}", local.to_string_lossy());
    let limit_arg = format!("--time-limit={seconds}");
    let serial = serial.to_string();
    let local_for_task = local.clone();

    let output = tauri::async_runtime::spawn_blocking(move || {
        let mut command = Command::new(exe);
        #[cfg(windows)]
        command.creation_flags(0x0800_0000);
        command
            .args([
                "-s", &serial, "--no-window", "--no-control", "--no-audio",
                &record_arg, &limit_arg,
            ])
            // A GUI-subsystem parent hands scrcpy an invalid stdin handle and
            // it blocks forever before the first frame; NUL-stdin avoids that.
            .stdin(Stdio::null())
            .output()
    })
    .await
    .map_err(|e| format!("record task failed: {e}"))?
    .map_err(|e| format!("failed to run scrcpy recorder: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let _ = fs::remove_file(&local_for_task);
        return Err(format!("scrcpy recording failed: {}", stderr.trim()));
    }
    let bytes = fs::metadata(&local_for_task).map(|m| m.len()).unwrap_or(0);
    if bytes == 0 {
        let _ = fs::remove_file(&local_for_task);
        return Err(format!(
            "scrcpy recorded no frames within {seconds}s (device startup can exceed the limit; retry with a longer duration)"
        ));
    }
    let path = local_for_task.to_string_lossy().to_string();
    Ok(RecordingView {
        path: path.clone(),
        bytes,
        seconds,
        channel: "scrcpy".to_string(),
        // scrcpy records one continuous file; rotation is handled by the
        // encoder restarting the video track, so there is a single segment.
        segments: vec![probe_segment(RecordingSegment {
            path,
            bytes,
            seconds,
            orientation: "unknown".to_string(),
            probe: None,
        })],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_plan_covers_exact_duration() {
        assert_eq!(segment_plan(0), vec![1]);
        assert_eq!(segment_plan(5), vec![5]);
        assert_eq!(segment_plan(30), vec![30]);
        assert_eq!(segment_plan(31), vec![30, 1]);
        assert_eq!(segment_plan(65), vec![30, 30, 5]);
        assert_eq!(segment_plan(180), vec![30, 30, 30, 30, 30, 30]);
        // Segments always sum back to the requested duration.
        assert_eq!(segment_plan(97).iter().sum::<u64>(), 97);
    }

    #[test]
    fn classifies_disk_full() {
        assert_eq!(
            classify_interrupt("adb: error: failed to copy: No space left on device"),
            Some(InterruptReason::DiskFull)
        );
        assert_eq!(
            classify_interrupt("There is not enough space on the disk."),
            Some(InterruptReason::DiskFull)
        );
        assert_eq!(
            classify_interrupt("write failed: ENOSPC"),
            Some(InterruptReason::DiskFull)
        );
    }

    #[test]
    fn classifies_device_gone() {
        assert_eq!(
            classify_interrupt("error: device offline"),
            Some(InterruptReason::DeviceGone)
        );
        assert_eq!(
            classify_interrupt("error: device 'X' not found"),
            Some(InterruptReason::DeviceGone)
        );
        assert_eq!(
            classify_interrupt("connection reset by peer"),
            Some(InterruptReason::DeviceGone)
        );
    }

    #[test]
    fn generic_encoder_error_is_not_misattributed() {
        assert_eq!(
            classify_interrupt("screenrecord failed: Permission denied"),
            None
        );
        assert_eq!(classify_interrupt("unexpected encoder error"), None);
    }

    #[test]
    fn interrupt_messages_are_user_actionable() {
        assert!(InterruptReason::DiskFull.message().contains("disk is full"));
        assert!(InterruptReason::DeviceGone.message().contains("disconnected"));
    }

    /// Build a minimal but structurally valid mp4: ftyp + moov(mvhd + one
    /// video trak(tkhd + mdia(hdlr vide + minf/stbl(stsd+stsz)))). Frame
    /// payloads are not needed — the probe only reads box headers.
    fn synthetic_mp4(timescale: u32, duration: u32, width: u32, height: u32, frames: u32) -> Vec<u8> {
        fn boxed(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
            let mut out = Vec::with_capacity(payload.len() + 8);
            out.extend_from_slice(&((payload.len() + 8) as u32).to_be_bytes());
            out.extend_from_slice(kind);
            out.extend_from_slice(payload);
            out
        }
        let mut mvhd = vec![0u8; 20];
        mvhd[12..16].copy_from_slice(&timescale.to_be_bytes());
        mvhd[16..20].copy_from_slice(&duration.to_be_bytes());

        let mut tkhd = vec![0u8; 84];
        tkhd[76..80].copy_from_slice(&(width << 16).to_be_bytes());
        tkhd[80..84].copy_from_slice(&(height << 16).to_be_bytes());

        let mut hdlr = vec![0u8; 12];
        hdlr[8..12].copy_from_slice(b"vide");

        let mut stsd = vec![0u8; 16];
        stsd[4..8].copy_from_slice(&1u32.to_be_bytes()); // entry_count
        stsd[12..16].copy_from_slice(b"avc1");

        let mut stsz = vec![0u8; 12];
        stsz[8..12].copy_from_slice(&frames.to_be_bytes());

        let stbl = boxed(b"stbl", &[boxed(b"stsd", &stsd), boxed(b"stsz", &stsz)].concat());
        let minf = boxed(b"minf", &stbl);
        let mdia = boxed(b"mdia", &[boxed(b"hdlr", &hdlr), minf].concat());
        let trak = boxed(b"trak", &[boxed(b"tkhd", &tkhd), mdia].concat());
        let moov = boxed(b"moov", &[boxed(b"mvhd", &mvhd), trak].concat());
        [boxed(b"ftyp", b"isom\0\0\0\0"), moov].concat()
    }

    #[test]
    fn probe_reads_qc_fields_from_mp4_headers() {
        let dir = std::env::temp_dir().join(format!("slate-probe-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("probe.mp4");
        // timescale 90000, duration 900000 → 10s; 1080x2400; 250 frames.
        std::fs::write(&path, synthetic_mp4(90_000, 900_000, 1080, 2400, 250)).unwrap();

        let probe = probe_mp4(&path).expect("synthetic mp4 should probe");
        assert_eq!(probe.brand, "isom");
        assert_eq!(probe.duration_ms, 10_000);
        assert_eq!((probe.width, probe.height), (1080, 2400));
        assert_eq!(probe.codec, "avc1");
        assert_eq!(probe.frames, 250);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 对真机录制产物做品控：`SLATE_PROBE_FILE=<mp4> cargo test -p
    /// device-console-app probe_real -- --ignored --nocapture`
    #[test]
    #[ignore = "requires SLATE_PROBE_FILE pointing to a real recording MP4; run manually"]
    fn probe_real_recording_artifact() {
        let path = std::env::var("SLATE_PROBE_FILE").expect("SLATE_PROBE_FILE not set");
        let probe = probe_mp4(Path::new(&path)).expect("real recording should probe");
        eprintln!("PROBE {probe:?}");
        assert!(probe.frames > 0, "recording carries zero frames");
        assert!(probe.duration_ms >= 1000, "recording shorter than 1s");
        assert!(probe.width > 0 && probe.height > 0, "zero geometry");
    }

    #[test]
    fn probe_rejects_garbage() {
        let dir = std::env::temp_dir().join(format!("slate-probe-test-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("garbage.mp4");
        std::fs::write(&path, b"not an mp4 at all").unwrap();
        assert!(probe_mp4(&path).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
