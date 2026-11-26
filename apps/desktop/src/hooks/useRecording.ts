import { invoke } from "@tauri-apps/api/core";

/** 离线品控：MP4 box 头解析结果。null = 探针不认识该文件（不等于内容不可用）。 */
export interface RecordingProbe {
  brand: string;
  durationMs: number;
  width: number;
  height: number;
  codec: string;
  frames: number;
}

export interface RecordingSegment {
  path: string;
  bytes: number;
  seconds: number;
  /** `landscape` / `portrait` / `unknown` as observed when the segment began. */
  orientation: string;
  probe?: RecordingProbe | null;
}

export interface RecordingView {
  path: string;
  bytes: number;
  seconds: number;
  /** `screenrecord` (device-side) or `scrcpy` (host-side fallback). */
  channel: string;
  /** Orientation-aligned segments in playback order (1 = no rotation). */
  segments: RecordingSegment[];
}

export async function recordScreen(serial: string, seconds: number): Promise<RecordingView> {
  return invoke<RecordingView>("device_console_record_screen", { serial, seconds });
}

export async function recordingSupport(serial: string): Promise<boolean> {
  return invoke<boolean>("device_console_recording_support", { serial });
}
