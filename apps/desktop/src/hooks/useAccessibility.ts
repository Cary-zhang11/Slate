import { invoke } from "@tauri-apps/api/core";

export interface AccessibilityNodeView {
  class: string;
  text: string;
  contentDesc: string;
  resourceId: string;
  bounds: string;
  clickable: boolean;
  scrollable: boolean;
  password: boolean;
  enabled: boolean;
}

export interface AccessibilitySnapshotView {
  serial: string;
  generation: number;
  capturedAt: number;
  source: string;
  rotation: string;
  nodes: AccessibilityNodeView[];
}

export async function captureAccessibility(
  serial: string
): Promise<AccessibilitySnapshotView> {
  return invoke<AccessibilitySnapshotView>("device_console_accessibility_snapshot", { serial });
}
