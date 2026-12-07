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

let discoveryInFlight: Promise<DiscoveredDeviceView[]> | null = null;

export function listDevices(): Promise<DiscoveredDeviceView[]> {
  return discoveryInFlight ??= invoke<DiscoveredDeviceView[]>("device_console_list_devices")
    .finally(() => { discoveryInFlight = null; });
}

const infoInFlight = new Map<string, Promise<DeviceInfoView>>();

export function readDeviceInfo(serial: string): Promise<DeviceInfoView> {
  const pending = infoInFlight.get(serial);
  if (pending) return pending;
  const request = invoke<DeviceInfoView>("device_console_device_info", { serial })
    .finally(() => infoInFlight.delete(serial));
  infoInFlight.set(serial, request);
  return request;
}

export async function listDeviceApps(serial: string): Promise<string[]> {
  return invoke<string[]>("device_console_list_apps", { serial });
}

export interface DeviceAppEntry {
  package: string;
  /** 设备上的展示名（跟随系统语言，中文机即中文）；未取到为 null。 */
  label: string | null;
  launchable: boolean;
}

/** 带展示名的应用列表；首次调用需推送 scrcpy server，可能耗时数秒。 */
export async function listDeviceAppsDetailed(
  serial: string,
  serverPath: string
): Promise<DeviceAppEntry[]> {
  return invoke<DeviceAppEntry[]>("device_console_list_apps_detailed", { serial, serverPath });
}
