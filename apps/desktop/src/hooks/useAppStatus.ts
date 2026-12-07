import { invoke } from "@tauri-apps/api/core";

export interface AppStatus {
  name: string;
  phase: string;
  devicesReady: boolean;
  liveMirrorSupported?: boolean;
}

const FALLBACK: AppStatus = {
  name: "Device Console",
  phase: "skeleton",
  devicesReady: false
};

export async function readAppStatus(): Promise<AppStatus> {
  try {
    const value = await invoke<Partial<AppStatus>>("device_console_status");
    return {
      name: typeof value.name === "string" ? value.name : FALLBACK.name,
      phase: typeof value.phase === "string" ? value.phase : FALLBACK.phase,
      devicesReady:
        typeof value.devicesReady === "boolean"
          ? value.devicesReady
          : FALLBACK.devicesReady,
      liveMirrorSupported: typeof value.liveMirrorSupported === "boolean" ? value.liveMirrorSupported : undefined
    };
  } catch {
    return FALLBACK;
  }
}
