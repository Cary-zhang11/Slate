import { invoke } from "@tauri-apps/api/core";

export const GATE_DEVICE_SERIAL = "XWN0221608022027";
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

// 精简模式几何收归后端：titlebarH/railW/footerH 为实测物理像素（反馈栏隐藏时
// 传 0）。开启后主窗 WM_SIZE/移动由 Rust 同步重算视频矩形，窗口拖动/缩放不再
// 出现错位窗口期。
export async function setCompactLayout(
  enabled: boolean,
  titlebarH: number,
  railW: number,
  footerH: number
): Promise<void> {
  try {
    await invoke("device_console_set_compact_layout", {
      enabled,
      titlebarH,
      railW,
      footerH
    });
  } catch {
    // 非 Windows 或后端未就绪：忽略，退回前端矩形推送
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

// 最近一次触摸注入失败的真实原因（之前被吞掉，界面只显示笼统"注入失败"）。
export let lastNativeError = "";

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
  } catch (error) {
    lastNativeError = String(error);
    return false;
  }
}

export async function nativeKey(
  action: "down" | "up",
  keycode: number,
  metaState = 0
): Promise<boolean> {
  try {
    const value = await invoke<boolean>("device_console_native_key", {
      action,
      keycode,
      metaState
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

// 滚轮注入：hscroll/vscroll 为 16.16 定点数（1.0 == 65536）。
export async function nativeScroll(
  x: number,
  y: number,
  hscroll: number,
  vscroll: number
): Promise<boolean> {
  try {
    const value = await invoke<boolean>("device_console_native_scroll", {
      x: Math.round(x),
      y: Math.round(y),
      hscroll: Math.round(hscroll),
      vscroll: Math.round(vscroll)
    });
    return value === true;
  } catch {
    return false;
  }
}

export async function expandPanel(
  kind: "notification" | "settings" | "collapse"
): Promise<boolean> {
  try {
    const value = await invoke<boolean>("device_console_expand_panel", { kind });
    return value === true;
  } catch {
    return false;
  }
}

export async function setScreenPower(on: boolean): Promise<boolean> {
  try {
    const value = await invoke<boolean>("device_console_set_screen_power", { on });
    return value === true;
  } catch {
    return false;
  }
}

export async function rotateDevice(): Promise<boolean> {
  try {
    const value = await invoke<boolean>("device_console_rotate_device");
    return value === true;
  } catch {
    return false;
  }
}

export async function getClipboard(): Promise<boolean> {
  try {
    const value = await invoke<boolean>("device_console_get_clipboard");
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

export type RendererMode =
  | "nativePrimary"
  | "nativeComposition"
  | "webCodecsFallback";

export type RendererPreference = "web" | "composition";

export async function getRendererPreference(): Promise<RendererPreference> {
  try {
    const value = await invoke<string>("device_console_get_renderer_preference");
    return value === "composition" ? "composition" : "web";
  } catch {
    return window.localStorage.getItem("slate.native") === "1" ? "composition" : "web";
  }
}

/// 设置面板选择：后端写启动配置（合成树只能在进程启动时建立），
/// 前端同步 slate.native，刷新后即可走对应的视频/操作路径。
export async function setRendererPreference(
  preference: RendererPreference
): Promise<boolean> {
  window.localStorage.setItem(
    "slate.native",
    preference === "composition" ? "1" : "0"
  );
  try {
    await invoke("device_console_set_renderer_preference", { mode: preference });
    return true;
  } catch {
    return false;
  }
}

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
