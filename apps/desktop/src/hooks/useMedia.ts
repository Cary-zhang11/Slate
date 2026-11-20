import { invoke } from "@tauri-apps/api/core";

export const GATE_DEVICE_SERIAL = "AN2FUT1B24002507";

export interface ScrcpyEmbedView {
  serial: string;
  childHwnd: number;
  parentHwnd: number;
  width: number;
  height: number;
}

export interface NativeSurfaceView {
  hwnd: number;
  parentHwnd: number;
  width: number;
  height: number;
}

export async function createNativeSurface(
  x: number,
  y: number,
  width: number,
  height: number
): Promise<NativeSurfaceView | null> {
  try {
    const value = await invoke<NativeSurfaceView | null>(
      "device_console_create_video_surface",
      { x, y, width, height }
    );
    return value;
  } catch {
    return null;
  }
}

export async function destroyNativeSurface(): Promise<boolean> {
  try {
    const value = await invoke<boolean>("device_console_destroy_video_surface");
    return value === true;
  } catch {
    return false;
  }
}

export async function startEmbeddedScrcpy(
  serial: string,
  x: number,
  y: number,
  width: number,
  height: number
): Promise<ScrcpyEmbedView | null> {
  try {
    const value = await invoke<ScrcpyEmbedView | null>("device_console_embed_scrcpy", {
      serial,
      x,
      y,
      width,
      height
    });
    return value;
  } catch {
    return null;
  }
}

export async function stopEmbeddedScrcpy(): Promise<boolean> {
  try {
    const value = await invoke<boolean>("device_console_stop_scrcpy");
    return value === true;
  } catch {
    return false;
  }
}
