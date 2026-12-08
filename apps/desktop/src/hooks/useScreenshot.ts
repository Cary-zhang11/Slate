import { invoke } from "@tauri-apps/api/core";

export interface ScreenshotView {
  path: string;
  width: number;
  height: number;
  bytes: number;
  clipboardCopied: boolean | null;
}

export async function captureScreenshot(serial: string): Promise<ScreenshotView> {
  return invoke<ScreenshotView>("device_console_capture_screenshot", { serial });
}

/** 在系统文件管理器中打开并选中文件（定位截图保存位置）。 */
export async function revealInFolder(path: string): Promise<void> {
  return invoke("device_console_reveal_in_folder", { path });
}

export function retryScreenshotCopy(path: string): Promise<void> {
  return invoke("device_console_retry_screenshot_copy", { path });
}

export function showSavedMedia(path: string, kind: "screenshot" | "recording", reveal = false): Promise<void> {
  return invoke("device_console_show_saved_media", { path, kind, reveal });
}
