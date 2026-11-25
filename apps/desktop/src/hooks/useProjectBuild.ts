import { invoke } from "@tauri-apps/api/core";

export interface ProjectPlanView {
  path: string;
  kind: string;
  trusted: boolean;
  tasks: string[];
}

export interface BuildRunView {
  path: string;
  phase: string;
  success: boolean;
  artifact: string | null;
  lines: string[];
  dropped: number;
}

export async function inspectProject(path: string): Promise<ProjectPlanView> {
  return invoke<ProjectPlanView>("device_console_inspect_project", { path });
}

export async function buildProject(
  path: string,
  task: string,
  trusted: boolean
): Promise<BuildRunView> {
  return invoke<BuildRunView>("device_console_build_project", { path, task, trusted });
}
