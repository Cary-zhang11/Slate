import assert from "node:assert/strict";
import test from "node:test";
import {
  acceptsMirrorEvent,
  canForwardMirrorKey,
  isMirrorInputTarget,
  planMirrorReconnect,
  shouldFocusMirrorFromPopup
} from "../../apps/desktop/src/features/mirror/interaction.ts";

test("a late event from the old stream cannot update or stop the new stream", () => {
  assert.equal(acceptsMirrorEvent("new", { requestId: "old" }), false);
  assert.equal(acceptsMirrorEvent("new", { requestId: "new" }), true);
  assert.equal(acceptsMirrorEvent(null, { requestId: "new" }), false);
  assert.equal(acceptsMirrorEvent("new", null), false);
});

test("explicitly selecting a new device invalidates pending keyboard input", () => {
  assert.equal(isMirrorInputTarget("device-a", "device-a"), true);
  assert.equal(isMirrorInputTarget("device-a", null), true);
  assert.equal(isMirrorInputTarget("device-a", "device-b"), false);
  assert.equal(isMirrorInputTarget(null, "device-a"), false);
});

const stage = {};
const key = (overrides = {}) => ({
  currentTarget: stage,
  target: stage,
  key: "v",
  defaultPrevented: false,
  isComposing: false,
  keyCode: 86,
  ...overrides
});

test("keyboard control requires focus on the stage itself, not a local control", () => {
  assert.equal(canForwardMirrorKey(true, key()), true);
  assert.equal(canForwardMirrorKey(true, key({ target: {} })), false);
  assert.equal(canForwardMirrorKey(false, key()), false);
});

test("composition, handled events and Tab remain local", () => {
  assert.equal(canForwardMirrorKey(true, key({ isComposing: true })), false);
  assert.equal(canForwardMirrorKey(true, key({ keyCode: 229 })), false);
  assert.equal(canForwardMirrorKey(true, key({ defaultPrevented: true })), false);
  assert.equal(canForwardMirrorKey(true, key({ key: "Tab" })), false);
});

test("a queued popup focus cannot override a later local interaction", () => {
  assert.equal(shouldFocusMirrorFromPopup(10, 11, true), false);
  assert.equal(shouldFocusMirrorFromPopup(10, 10, true), false);
  assert.equal(shouldFocusMirrorFromPopup(11, 10, true), true);
  assert.equal(shouldFocusMirrorFromPopup(undefined, 10, true), false);
});

test("reconnect stays on the same device for two attempts, even when discovery temporarily fails", () => {
  assert.deepEqual(planMirrorReconnect("a", "a", 0), { kind: "retry", attempt: 1 });
  assert.deepEqual(planMirrorReconnect("a", "a", 1), { kind: "retry", attempt: 2 });
  assert.deepEqual(planMirrorReconnect("a", "a", 2), { kind: "exhausted" });
  assert.deepEqual(planMirrorReconnect("a", "b", 1), { kind: "switch" });
});
