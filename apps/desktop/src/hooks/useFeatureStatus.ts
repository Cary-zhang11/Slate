import { invoke } from "@tauri-apps/api/core";

export interface FeatureStatus {
  mcpEnabled: boolean;
  trustedProjects: number;
  activeSessions: number;
}

const FALLBACK: FeatureStatus = {
  mcpEnabled: false,
  trustedProjects: 0,
  activeSessions: 0
};

export async function readFeatureStatus(): Promise<FeatureStatus> {
  try {
    const value = await invoke<Partial<FeatureStatus>>("device_console_features");
    return {
      mcpEnabled:
        typeof value.mcpEnabled === "boolean" ? value.mcpEnabled : FALLBACK.mcpEnabled,
      trustedProjects:
        typeof value.trustedProjects === "number"
          ? value.trustedProjects
          : FALLBACK.trustedProjects,
      activeSessions:
        typeof value.activeSessions === "number"
          ? value.activeSessions
          : FALLBACK.activeSessions
    };
  } catch {
    return FALLBACK;
  }
}
