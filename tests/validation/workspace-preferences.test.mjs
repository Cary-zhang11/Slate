import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { stripTypeScriptTypes } from "node:module";
import test from "node:test";

const source = await readFile(new URL("../../apps/desktop/src/workspacePreferences.ts", import.meta.url), "utf8");
const { readWorkspacePreferences } = await import(`data:text/javascript,${encodeURIComponent(stripTypeScriptTypes(source))}`);

test("workspace restore accepts only layout preferences, never a device selection", () => {
  const read = value => readWorkspacePreferences({ getItem: () => value });
  assert.deepEqual(read(JSON.stringify({
    viewMode: "compact", tab: "apps", sidebarWidth: 291, sideHidden: true, inspectorHidden: false,
    compactRailHidden: false, selectedSerial: "must-not-be-restored"
  })), {
    viewMode: "compact", tab: "apps", sidebarWidth: 291, sideHidden: true,
    inspectorHidden: false, compactRailHidden: false
  });
  assert.deepEqual(read('{"viewMode":"x","tab":"projects","sidebarWidth":99999,"inspectorHidden":1}'), {});
  assert.deepEqual(read("not json"), {});
});
