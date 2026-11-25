import { invoke } from "@tauri-apps/api/core";

export interface RecordingSegment {
  path: string;
  bytes: number;
  seconds: number;
  /** `landscape` / `portrait` / `unknown` as observed when the segment began. */
  orientation: string;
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
