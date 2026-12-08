import type { ConsoleState } from "./consoleState";

export const WORKSPACE_PREFERENCES_KEY = "slate.workspace.v1";
type WorkspacePreferences = Partial<Pick<ConsoleState,
  "viewMode" | "tab" | "sideHidden" | "inspectorHidden" | "compactRailHidden">> & { sidebarWidth?: number };

export function readWorkspacePreferences(storage: Pick<Storage, "getItem">): WorkspacePreferences {
  try {
    const value: unknown = JSON.parse(storage.getItem(WORKSPACE_PREFERENCES_KEY) ?? "null");
    if (!value || typeof value !== "object" || Array.isArray(value)) return {};
    const raw = value as Record<string, unknown>;
    const preferences: WorkspacePreferences = {};
    if (raw.viewMode === "full" || raw.viewMode === "compact") preferences.viewMode = raw.viewMode;
    if (raw.tab === "settings" || raw.tab === "info" || raw.tab === "apps" || raw.tab === "crashes" || raw.tab === "mcp")
      preferences.tab = raw.tab;
    for (const field of ["sideHidden", "inspectorHidden", "compactRailHidden"] as const) {
      if (typeof raw[field] === "boolean") preferences[field] = raw[field];
    }
    if (typeof raw.sidebarWidth === "number" && raw.sidebarWidth >= 150 && raw.sidebarWidth <= 420)
      preferences.sidebarWidth = raw.sidebarWidth;
    return preferences;
  } catch {
    return {};
  }
}
