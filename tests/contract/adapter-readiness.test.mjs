import test from "node:test";
import assert from "node:assert/strict";
import {
  HOST_CAPABILITIES,
  IOS_TRUST_STATES,
  MAC_BLIND_DEVELOPMENT,
  SIMULATOR_STATES,
  WINDOWS_NOT_RUN,
  assertNoReadyClaims
} from "./support/adapter-readiness.mjs";

test("Windows adapter does not claim iOS capabilities", () => {
  assert.deepEqual(HOST_CAPABILITIES.windows, [
    "media_embed",
    "input",
    "ime",
    "adb_coexistence",
    "package_install"
  ]);
  assert.ok(assertNoReadyClaims(WINDOWS_NOT_RUN));
});

test("macOS adapter includes iOS and Android routes but claims none as verified", () => {
  assert.ok(HOST_CAPABILITIES.mac.includes("ios_device"));
  assert.ok(HOST_CAPABILITIES.mac.includes("ios_simulator"));
  assert.ok(HOST_CAPABILITIES.mac.includes("android_device"));
  assert.ok(assertNoReadyClaims(MAC_BLIND_DEVELOPMENT));
});

test("iOS trust blocker states are actionable but unknown is not", () => {
  const actionable = IOS_TRUST_STATES.filter(state => state.actionable).map(state => state.state);
  assert.deepEqual(actionable, [
    "requires_trust",
    "requires_developer_mode",
    "pairing_required"
  ]);
});

test("only a booted simulator can deploy", () => {
  const deployable = SIMULATOR_STATES.filter(state => state.canDeploy).map(state => state.state);
  assert.deepEqual(deployable, ["booted"]);
});
