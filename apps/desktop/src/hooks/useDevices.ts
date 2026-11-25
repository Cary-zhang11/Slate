import { invoke } from "@tauri-apps/api/core";

export interface DiscoveredDeviceView {
  serial: string;
  state: string;
  usable: boolean;
}

export interface DeviceInfoView {
  model: string | null;
  apiLevel: string | null;
  release: string | null;
  abi: string | null;
  density: string | null;
  width: number | null;
  height: number | null;
  batteryLevel: number | null;
  rotation: string | null;
}

export async function listDevices(): Promise<DiscoveredDeviceView[]> {
  return invoke<DiscoveredDeviceView[]>("device_console_list_devices");
}

export async function readDeviceInfo(serial: string): Promise<DeviceInfoView> {
  return invoke<DeviceInfoView>("device_console_device_info", { serial });
}

export async function listDeviceApps(serial: string): Promise<string[]> {
  return invoke<string[]>("device_console_list_apps", { serial });
}