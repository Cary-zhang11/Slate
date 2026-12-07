import { invoke } from "@tauri-apps/api/core";
import type { DiscoveredDeviceView } from "./useDevices";

export interface AvdInfo {
  name: string;
  ownedByUs: boolean;
  serial: string | null;
  launchId: number | null;
  ready: boolean;
  externalCount: number;
}

export interface AvdStartResult {
  name: string;
  started: boolean;
  reason: string | null;
  serial: string | null;
  launchId: number | null;
}

export interface AvdLaunchWatch {
  name: string;
  serial: string;
  launchId: number;
  deadline: number;
}

export function isEmulatorSerial(serial: string): boolean {
  return /^emulator-[1-9]\d{0,4}$/.test(serial) && Number(serial.slice(9)) <= 65535;
}

export function avdDeviceSerial(avd: AvdInfo, devices: DiscoveredDeviceView[]): string | null {
  return avd.ready && avd.serial && isEmulatorSerial(avd.serial)
    && devices.some(device => device.serial === avd.serial && device.usable)
    ? avd.serial
    : null;
}

export function observeAvdLaunch(
  watch: AvdLaunchWatch,
  avds: AvdInfo[] | null,
  devices: DiscoveredDeviceView[] | null,
  now: number
): "waiting" | "ready" | "exited" | "timeout" | "unauthorized" {
  if (now >= watch.deadline) return "timeout";
  if (!avds) return "waiting";
  const target = avds.find(avd => avd.ownedByUs && avd.name === watch.name
    && avd.serial === watch.serial && avd.launchId === watch.launchId);
  if (!target) return "exited";
  if (devices?.some(device => device.serial === watch.serial && device.state === "unauthorized")) {
    return "unauthorized";
  }
  return devices && avdDeviceSerial(target, devices) ? "ready" : "waiting";
}

export function defaultDeviceSerial(selected: string | null, devices: DiscoveredDeviceView[]): string | null {
  if (selected && devices.some(device => device.serial === selected)) return selected;
  // Emulator selection is an explicit row click or an exact ready launch, not an ADB-order fallback.
  return devices.find(device => device.usable && !isEmulatorSerial(device.serial))?.serial ?? null;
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
