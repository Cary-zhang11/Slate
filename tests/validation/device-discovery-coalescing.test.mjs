import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import test from "node:test";

test("concurrent desktop views share an ADB scan and can retry after settlement", async (t) => {
  const source = new URL("../../apps/desktop/src/hooks/useDevices.ts", import.meta.url);
  const js = stripTypeScriptTypes(readFileSync(source, "utf8")).replace(
    'import { invoke } from "@tauri-apps/api/core";',
    "const invoke = (...args) => globalThis.mockDiscoveryInvoke(...args);"
  );
  const pending = [];
  globalThis.mockDiscoveryInvoke = t.mock.fn((command) => {
    assert.equal(command, "device_console_list_devices");
    return new Promise((resolve, reject) => pending.push({ resolve, reject }));
  });
  t.after(() => { delete globalThis.mockDiscoveryInvoke; });
  const { listDevices } = await import(`data:text/javascript;base64,${Buffer.from(js).toString("base64")}`);
  const first = listDevices();
  const second = listDevices();
  assert.equal(globalThis.mockDiscoveryInvoke.mock.callCount(), 1);
  pending[0].reject(Error("ADB unavailable"));
  await Promise.all([assert.rejects(first, /ADB unavailable/), assert.rejects(second, /ADB unavailable/)]);
  const retry = listDevices();
  const device = { serial: "test", state: "device", usable: true };
  pending[1].resolve([device]);
  assert.deepEqual(await retry, [device]);
  const fresh = listDevices();
  assert.equal(globalThis.mockDiscoveryInvoke.mock.callCount(), 3, "do not cache stale device lists");
  pending[2].resolve([]);
  assert.deepEqual(await fresh, []);
});
