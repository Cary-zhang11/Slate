import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const source = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), "utf8");
const config = JSON.parse(source("apps/desktop/src-tauri/tauri.conf.json"));

test("the MSI bundles the bridge in the desktop EXE directory without requiring it for dev", () => {
  assert.match(config.build.beforeBundleCommand, /node .*tools\/release\/stage-msi-bridge\.mjs$/);
  assert.equal(config.build.beforeDevCommand, "npm run dev");
  assert.ok(!config.bundle.externalBin?.length);
  const wix = config.bundle.windows?.wix;
  assert.ok(wix?.fragmentPaths.includes("../../../tools/release/mcp-bridge.wxs"));
  assert.ok(wix.componentRefs.includes("SlateMcpBridge"));
  const fragment = source("tools/release/mcp-bridge.wxs");
  assert.match(fragment, /<DirectoryRef Id="INSTALLDIR">/);
  assert.match(fragment, /<Component Id="SlateMcpBridge"[^>]+>/);
  assert.match(fragment, /<File [^>]*Name="device-console-mcp-bridge\.exe"/);
  assert.match(source("apps/desktop/src-tauri/src/lib.rs"),
    /"device-console-mcp-bridge\.exe"[\s\S]*?let path = dir\.join\(name\);/);
});
