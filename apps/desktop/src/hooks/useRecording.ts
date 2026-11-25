import { invoke } from "@tauri-apps/api/core";

export interface RecordingView {
  path: string;
  bytes: number;
  seconds: number;
  /** `screenrecord` (device-side) or `scrcpy` (host-side fallback). */
  channel: string;
}

export async function recordScreen(serial: string, seconds: number): Promise<RecordingView> {
  return invoke<RecordingView>("device_console_record_screen", { serial, seconds });
}

export async function recordingSupport(serial: string): Promise<boolean> {
  return invoke<boolean>("device_console_recording_support", { serial });
}
