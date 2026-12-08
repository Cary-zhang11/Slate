import { invoke, isTauri } from "@tauri-apps/api/core";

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

let videoPopupUpdate = Promise.resolve();
/** Win32's owned video popup is above the WebView; hide its window, not the stream. */
export function setVideoPopupCovered(covered: boolean): Promise<void> {
  if (!isTauri()) return Promise.resolve();
  // A close from an unmount must finish before a new catalog can claim the popup.
  const next = videoPopupUpdate.then(() => invoke<void>("device_console_set_video_popup_covered", { covered }));
  videoPopupUpdate = next.catch(() => {});
  return next;
}

// 精简模式几何收归后端：titlebarH/railW/footerH 为实测物理像素（反馈栏隐藏时
// 传 0）。开启后主窗 WM_SIZE/移动由 Rust 同步重算视频矩形，窗口拖动/缩放不再
// 出现错位窗口期。
export async function setCompactLayout(
  enabled: boolean,
  titlebarH: number,
  railW: number,
  footerH: number
): Promise<boolean> {
  try {
    return await invoke<boolean>("device_console_set_compact_layout", {
      enabled,
      titlebarH,
      railW,
      footerH
    });
  } catch {
    // 非 Windows 或后端未就绪：忽略，退回前端矩形推送
    return false;
  }
}

export interface NativeStreamView {
  serial: string;
  scid: string;
  port: number;
  width: number;
  height: number;
  webBinary?: boolean;
  profile?: VideoProfile;
}

export async function startNativeScrcpy(
  serial: string,
  serverPath: string,
  requestId: string,
  binaryVideo = false
): Promise<NativeStreamView | null> {
  try {
    return await invoke<NativeStreamView>("device_console_start_native_scrcpy", {
      serial,
      serverPath,
      requestId,
      ...(binaryVideo ? { binaryVideo } : {})
    });
  } catch {
    return null;
  }
}

export async function stopNativeScrcpy(requestId: string | null): Promise<boolean> {
  try {
    const value = await invoke<boolean>("device_console_stop_native_scrcpy", { requestId });
    return value === true;
  } catch {
    return false;
  }
}

export async function nativeTouch(
  requestId: string,
  action: "down" | "move" | "up",
  x: number,
  y: number,
  pointerId = 0
): Promise<{ ok: true } | { ok: false; error: string }> {
  try {
    const value = await invoke<boolean>("device_console_native_touch", {
      requestId,
      action,
      x: Math.round(x),
      y: Math.round(y),
      pointerId
    });
    return value === true ? { ok: true } : { ok: false, error: "触摸未发送" };
  } catch (error) {
    return { ok: false, error: String(error) };
  }
}

export async function nativeTapKey(
  requestId: string,
  keycode: number,
  metaState = 0
): Promise<boolean> {
  try {
    const value = await invoke<boolean>("device_console_native_key", {
      requestId,
      action: "tap",
      keycode,
      metaState
    });
    return value === true;
  } catch {
    return false;
  }
}

export async function nativeText(requestId: string, text: string): Promise<boolean> {
  try {
    const value = await invoke<boolean>("device_console_native_text", { requestId, text });
    return value === true;
  } catch {
    return false;
  }
}

// 滚轮注入：hscroll/vscroll 为 16.16 定点数（1.0 == 65536）。
export async function nativeScroll(
  requestId: string,
  x: number,
  y: number,
  hscroll: number,
  vscroll: number
): Promise<boolean> {
  try {
    const value = await invoke<boolean>("device_console_native_scroll", {
      requestId,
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
  requestId: string,
  kind: "notification" | "settings" | "collapse"
): Promise<boolean> {
  try {
    const value = await invoke<boolean>("device_console_expand_panel", { requestId, kind });
    return value === true;
  } catch {
    return false;
  }
}

export async function setScreenPower(requestId: string, on: boolean): Promise<boolean> {
  try {
    const value = await invoke<boolean>("device_console_set_screen_power", { requestId, on });
    return value === true;
  } catch {
    return false;
  }
}

export async function rotateDevice(requestId: string): Promise<boolean> {
  try {
    const value = await invoke<boolean>("device_console_rotate_device", { requestId });
    return value === true;
  } catch {
    return false;
  }
}

export async function getClipboard(requestId: string): Promise<boolean> {
  try {
    const value = await invoke<boolean>("device_console_get_clipboard", { requestId });
    return value === true;
  } catch {
    return false;
  }
}

export async function nativeReleaseInputs(requestId: string): Promise<boolean> {
  try {
    return await invoke<boolean>("device_console_native_release_inputs", { requestId }) === true;
  } catch {
    return false;
  }
}

export type RendererMode =
  | "nativePrimary"
  | "nativeComposition"
  | "webCodecsFallback";

export type RendererPreference = "web" | "composition";

export interface VideoProfile {
  maxSize: number;
  maxFps: number;
  bitRate: number;
}

export interface VideoProfileView extends VideoProfile {
  persisted: boolean;
  warning?: string | null;
}

export type VideoProfileScope = "physical" | "emulator";

export function getVideoProfile(scope: VideoProfileScope): Promise<VideoProfileView> {
  return invoke<VideoProfileView>("device_console_get_video_profile", { scope });
}

export function saveVideoProfile(scope: VideoProfileScope, profile: VideoProfile): Promise<void> {
  return invoke<void>("device_console_set_video_profile", { scope, profile });
}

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
