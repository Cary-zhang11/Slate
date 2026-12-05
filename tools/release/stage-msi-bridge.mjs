import { spawnSync } from "node:child_process";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

// Tauri calls this after building the desktop and before bundling it.
if (process.env.TAURI_ENV_PLATFORM === "windows") {
  const target = process.env.TAURI_ENV_TARGET_TRIPLE;
  if (!/^(x86_64|i686|aarch64)-pc-windows-msvc$/.test(target ?? "")) {
    throw new Error(`Unsupported Windows bridge target: ${target ?? "(unset)"}`);
  }

  const workspace = fileURLToPath(new URL("../../", import.meta.url));
  const bridge = "device-console-mcp-bridge";
  const result = spawnSync("cargo", [
    "build", "--locked", "--offline", "--release",
    "--package", bridge, "--bin", bridge,
    "--target", target, "--target-dir", join(workspace, "target", "slate-msi-bridge"),
  ], { cwd: workspace, stdio: "inherit" });
  if (result.error) throw result.error;
  if (result.status !== 0) {
    throw new Error(`Bridge build failed (${result.signal ?? result.status})`);
  }
}
