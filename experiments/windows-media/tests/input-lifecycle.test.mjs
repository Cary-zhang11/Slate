import test from "node:test";
import assert from "node:assert/strict";
import { InputLifecycle } from "../src/input/lifecycle.mjs";

test("focus loss releases every active key and touch once", () => {
  const input = new InputLifecycle();
  input.keyDown("A");
  input.keyDown("A");
  input.touchDown(1, { x: 10, y: 20, generation: 1 });

  const events = input.focusLost();

  assert.deepEqual(events, [
    { type: "keyup", key: "A", reason: "focus-lost" },
    { type: "touchup", id: 1, reason: "focus-lost" }
  ]);
  assert.deepEqual(input.activeKeys(), []);
  assert.deepEqual(input.activeTouches(), []);
});

test("disconnect releases active input once with the disconnect reason", () => {
  const input = new InputLifecycle();
  input.keyDown("Enter");

  const first = input.disconnect();
  const second = input.disconnect();

  assert.deepEqual(first, [
    { type: "keyup", key: "Enter", reason: "disconnect" }
  ]);
  assert.deepEqual(second, []);
});

test("moving an unknown touch is rejected", () => {
  const input = new InputLifecycle();

  assert.throws(
    () => input.touchMove(7, { x: 1, y: 2, generation: 1 }),
    /UNKNOWN_TOUCH/
  );
});
