import { invoke } from "@tauri-apps/api/core";

export interface ProjectPlanView {
  path: string;
  kind: string;
  trusted: boolean;
  tasks: string[];
}

export interface BuildRunView {
  path: string;
  /** Task id under which the build is registered (queryable via get_task). */
  taskId: string;
  phase: string;
  success: boolean;
  /** Primary installable APK resolved from build output, if any. */
  artifact: string | null;
  /** Full install set; more than one entry means a split-APK install. */
  artifactFiles: string[];
  lines: string[];
  dropped: number;
}

export interface InstallView {
  serial: string;
  success: boolean;
  split: boolean;
  files: string[];
  output: string;
}

export async function inspectProject(path: string): Promise<ProjectPlanView> {
  return invoke<ProjectPlanView>("device_console_inspect_project", { path });
}

export async function buildProject(
  path: string,
  task: string,
  confirmedProjectPath: string
): Promise<BuildRunView> {
  return invoke<BuildRunView>("device_console_build_project", { path, task, confirmedProjectPath });
}

/** Cancel the in-flight build, killing only the process tree this app started. */
export async function cancelBuild(): Promise<boolean> {
  return invoke<boolean>("device_console_cancel_build");
}

/** Install the resolved APK set onto a specific device (serial required). */
export async function installBuild(
  project: string,
  serial: string,
  artifact?: string | null
): Promise<InstallView> {
  return invoke<InstallView>("device_console_install_build", {
    project,
    serial,
    artifact: artifact ?? null,
  });
}
