import { invoke } from "@tauri-apps/api/core";

export interface CapabilityView {
  name: string;
  state: string;
  reason: string;
}

export async function readCapabilities(): Promise<CapabilityView[]> {
  try {
    const value = await invoke<CapabilityView[] | null>("device_console_capabilities");
    if (!Array.isArray(value)) return [];
    return value.filter(
      item =>
        typeof item?.name === "string" &&
        typeof item?.state === "string" &&
        typeof item?.reason === "string"
    );
  } catch {
    return [];
  }
}
