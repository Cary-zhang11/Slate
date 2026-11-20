import { invoke } from "@tauri-apps/api/core";

export const GATE_DEVICE_SERIAL = "AN2FUT1B24002507";
export const NATIVE_SCRCPY_SERVER =
  "D:/Slate/evidence/local/scrcpy-v5.0.1/unpacked/scrcpy-win64-v5.0.1/scrcpy-server";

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

export async function resizeNativeSurface(
  x: number,
  y: number,
  width: number,
  height: number
): Promise<boolean> {
  try {
    const value = await invoke<boolean>("device_console_resize_video_surface", {
      x,
      y,
      width,
      height
    });
    return value === true;
  } catch {
    return false;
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

export interface NativeStreamView {
  serial: string;
  scid: string;
  port: number;
  width: number;
  height: number;
}

export async function startNativeScrcpy(
  serial: string,
  serverPath: string
): Promise<NativeStreamView | null> {
  try {
    return await invoke<NativeStreamView>("device_console_start_native_scrcpy", {
      serial,
      serverPath
    });
  } catch {
    return null;
  }
}

export async function stopNativeScrcpy(): Promise<boolean> {
  try {
    const value = await invoke<boolean>("device_console_stop_native_scrcpy");
    return value === true;
  } catch {
    return false;
  }
}

export async function nativeTouch(
  action: "down" | "move" | "up",
  x: number,
  y: number,
  pointerId = 0
): Promise<boolean> {
  try {
    const value = await invoke<boolean>("device_console_native_touch", {
      action,
      x: Math.round(x),
      y: Math.round(y),
      pointerId
    });
    return value === true;
  } catch {
    return false;
  }
}

export async function nativeKey(action: "down" | "up", keycode: number): Promise<boolean> {
  try {
    const value = await invoke<boolean>("device_console_native_key", {
      action,
      keycode,
      metaState: 0
    });
    return value === true;
  } catch {
    return false;
  }
}

export async function nativeText(text: string): Promise<boolean> {
  try {
    const value = await invoke<boolean>("device_console_native_text", { text });
    return value === true;
  } catch {
    return false;
  }
}

export async function nativeReleaseInputs(): Promise<number> {
  try {
    const value = await invoke<number>("device_console_native_release_inputs");
    return typeof value === "number" ? value : 0;
  } catch {
    return 0;
  }
}

export type RendererMode = "nativePrimary" | "webCodecsFallback";

export async function getRendererMode(): Promise<RendererMode> {
  try {
    return await invoke<RendererMode>("device_console_get_renderer_mode");
  } catch {
    return "nativePrimary";
  }
}

export async function setRendererMode(mode: RendererMode): Promise<RendererMode> {
  try {
    return await invoke<RendererMode>("device_console_set_renderer_mode", { mode });
  } catch {
    return "nativePrimary";
  }
}

export async function getFallbackReason(): Promise<string> {
  try {
    return (await invoke<string | null>("device_console_get_fallback_reason")) ?? "";
  } catch {
    return "";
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
