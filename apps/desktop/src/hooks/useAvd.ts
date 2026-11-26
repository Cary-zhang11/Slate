import { invoke } from "@tauri-apps/api/core";

export interface AvdInfo {
  name: string;
  ownedByUs: boolean;
}

export interface AvdStartResult {
  name: string;
  started: boolean;
  reason: string | null;
}

export async function listAvds(): Promise<AvdInfo[]> {
  return invoke<AvdInfo[]>("device_console_list_avds");
}

export async function startAvd(name: string): Promise<AvdStartResult> {
  return invoke<AvdStartResult>("device_console_start_avd", { name });
}

export async function stopAvd(name: string): Promise<boolean> {
  return invoke<boolean>("device_console_stop_avd", { name });
}

/** 关闭任意来源的模拟器实例（adb emu kill）；仅接受 emulator-* 序列号。 */
export async function stopEmulator(serial: string): Promise<boolean> {
  return invoke<boolean>("device_console_stop_emulator", { serial });
}

export async function virtualizationStatus(): Promise<string> {
  return invoke<string>("device_console_virtualization_status");
}
