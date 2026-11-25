import { invoke } from "@tauri-apps/api/core";

export interface ToolView {
  name: string;
  scope: string;
  description: string;
}

export interface ToolManifestView {
  version: number;
  tools: ToolView[];
}

export async function readTools(): Promise<ToolManifestView | null> {
  try {
    const value = await invoke<ToolManifestView | null>("device_console_tools");
    if (!value || typeof value.version !== "number" || !Array.isArray(value.tools)) {
      return null;
    }
    return {
      version: value.version,
      tools: value.tools.filter(
        item => typeof item?.name === "string" && typeof item?.scope === "string" && typeof item?.description === "string"
      )
    };
  } catch {
    return null;
  }
}

export interface BridgePathView {
  path: string;
  exists: boolean;
}

export async function readBridgePath(): Promise<BridgePathView | null> {
  try {
    const value = await invoke<BridgePathView>("device_console_mcp_bridge_path");
    if (typeof value?.path !== "string" || typeof value?.exists !== "boolean") {
      return null;
    }
    return value;
  } catch {
    return null;
  }
}

export async function readMcpEnabled(): Promise<boolean | null> {
  try {
    const value = await invoke<boolean>("device_console_mcp_enabled");
    return typeof value === "boolean" ? value : null;
  } catch {
    return null;
  }
}

export async function writeMcpEnabled(enabled: boolean): Promise<boolean | null> {
  try {
    const value = await invoke<boolean>("device_console_mcp_set_enabled", { enabled });
    return typeof value === "boolean" ? value : null;
  } catch {
    return null;
  }
}

export interface DiagnosticsView {
  path: string;
  bytes: number;
  redactions: number;
  json: string;
}

/** Export a sanitized diagnostics bundle; opt-in, user-initiated, no telemetry. */
export async function exportDiagnostics(): Promise<DiagnosticsView> {
  return invoke<DiagnosticsView>("device_console_export_diagnostics");
}
