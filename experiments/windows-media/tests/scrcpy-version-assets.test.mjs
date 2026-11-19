import test from "node:test";
import assert from "node:assert/strict";
import { pinScrcpyAssets } from "../src/scrcpy/version-assets.mjs";

function pinnedManifest(overrides = {}) {
  return {
    status: "PINNED",
    selectedVersion: "v5.0.1",
    client: { version: "v5.0.1", sha256: "a".repeat(64) },
    server: { version: "v5.0.1", sha256: "b".repeat(64) },
    protocolDocCommit: "a60891aea193d92e7e5c3942700eca63f9d19a5f",
    ...overrides
  };
}

test("rejects a manifest that is still blocked", () => {
  assert.throws(
    () => pinScrcpyAssets({ status: "BLOCKED", selectedVersion: null }),
    /BLOCKED/
  );
});

test("rejects client and server versions that do not match exactly", () => {
  const manifest = pinnedManifest({
    server: { version: "v5.0.0", sha256: "b".repeat(64) }
  });
  assert.throws(() => pinScrcpyAssets(manifest), /VERSION_MISMATCH/);
});

test("rejects a pinned pair without a SHA-256 for each artifact", () => {
  const manifest = pinnedManifest({
    client: { version: "v5.0.1" }
  });
  assert.throws(() => pinScrcpyAssets(manifest), /MISSING_HASH/);
});

test("returns the pinned identity when client and server are exactly matched", () => {
  const manifest = pinnedManifest();
  assert.deepEqual(pinScrcpyAssets(manifest), {
    version: "v5.0.1",
    clientSha256: "a".repeat(64),
    serverSha256: "b".repeat(64),
    protocolDocCommit: "a60891aea193d92e7e5c3942700eca63f9d19a5f"
  });
});
