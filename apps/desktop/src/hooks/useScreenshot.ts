import { invoke } from "@tauri-apps/api/core";

export interface ScreenshotView {
  path: string;
  width: number;
  height: number;
  bytes: number;
}

export async function captureScreenshot(serial: string): Promise<ScreenshotView> {
  return invoke<ScreenshotView>("device_console_capture_screenshot", { serial });
}
