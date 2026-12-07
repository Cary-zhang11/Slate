import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const root = new URL("../../", import.meta.url);
const read = (path) => readFileSync(new URL(path, root), "utf8");

test("non-Windows Tauri builds have a PNG window icon", () => {
  const config = JSON.parse(read("apps/desktop/src-tauri/tauri.conf.json"));
  const icon = config.bundle.icon.find((path) => path.endsWith(".png"));
  assert.ok(icon);
  const data = readFileSync(new URL(`apps/desktop/src-tauri/${icon}`, root));
  assert.equal(data.subarray(0, 8).toString("hex"), "89504e470d0a1a0a");
  assert.equal(data[25], 6, "Tauri codegen expects RGBA PNG");
});

test("Windows mirror state is not registered on macOS", () => {
  const entry = read("apps/desktop/src-tauri/src/lib.rs");
  assert.match(entry, /#\[cfg\(target_os = "windows"\)\]\s+let builder = builder[\s\S]+?\.manage\(media::ScrcpyState::default\(\)\)[\s\S]+?\.manage\(video_surface::NativeSurfaceState::default\(\)\);/);
  const ipc = read("apps/desktop/src-tauri/src/mcp_ipc.rs");
  assert.match(ipc, /#\[cfg\(windows\)\]\s+use crate::video_surface::\{/);
  assert.match(ipc, /#\[cfg\(windows\)\]\s+fn execute_input_tool\(/);
  for (const path of ["recording.rs", "mcp_session.rs"]) {
    assert.doesNotMatch(read(`apps/desktop/src-tauri/src/${path}`), /crate::media::/);
  }
});
