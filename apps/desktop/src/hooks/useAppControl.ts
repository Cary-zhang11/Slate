import { invoke } from "@tauri-apps/api/core";

export interface LaunchTargetView {
  package: string;
  component: string | null;
  launchable: boolean;
  reason: string | null;
}

export interface ControlStatusView {
  hasLease: boolean;
  holder: string | null;
  expiresAt: number | null;
  now: number;
}

export async function resolveApp(serial: string, packageName: string): Promise<LaunchTargetView> {
  return invoke<LaunchTargetView>("device_console_resolve_app", { serial, package: packageName });
}

async function withWriteLease<T>(action: () => Promise<T>): Promise<T> {
  await invoke<ControlStatusView>("device_console_acquire_control");
  try {
    return await action();
  } finally {
    await invoke<ControlStatusView>("device_console_release_control");
  }
}

export async function launchApp(serial: string, packageName: string): Promise<void> {
  await withWriteLease(() =>
    invoke<boolean>("device_console_launch_app", { serial, package: packageName })
  );
}

export async function stopApp(serial: string, packageName: string): Promise<void> {
  await withWriteLease(() =>
    invoke<boolean>("device_console_stop_app", { serial, package: packageName })
  );
}

export async function installApp(serial: string, apkPath: string): Promise<void> {
  await withWriteLease(() =>
    invoke<boolean>("device_console_install_app", { serial, apkPath })
  );
}

export async function uninstallApp(serial: string, packageName: string): Promise<void> {
  await withWriteLease(() =>
    invoke<boolean>("device_console_uninstall_app", { serial, package: packageName })
  );
}
