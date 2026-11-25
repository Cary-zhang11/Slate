import { invoke } from "@tauri-apps/api/core";

export interface LogLineView {
  text: string;
  crashSource: string | null;
}

export interface DeviceLogView {
  serial: string;
  source: string;
  lines: LogLineView[];
  crashCount: number;
  truncated: boolean;
}

export async function readDeviceLogs(
  serial: string,
  filter: string,
  maxLines: number
): Promise<DeviceLogView> {
  return invoke<DeviceLogView>("device_console_device_logs", {
    serial,
    filter,
    maxLines
  });
}
