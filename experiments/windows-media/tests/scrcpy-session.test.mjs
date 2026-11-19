import test from "node:test";
import assert from "node:assert/strict";
import { ScrcpySession } from "../src/scrcpy/session.mjs";

function metadata(overrides = {}) {
  return {
    version: "v5.0.1",
    deviceName: "Pixel",
    codecId: "h264",
    width: 1080,
    height: 2400,
    rotation: 0,
    ...overrides
  };
}

test("starts streaming with metadata matching the pinned version", () => {
  const session = new ScrcpySession({
    expectedVersion: "v5.0.1",
    metadata: metadata()
  });

  assert.equal(session.start().state, "streaming");
});

test("refuses to start when stream metadata version differs", () => {
  const session = new ScrcpySession({
    expectedVersion: "v5.0.1",
    metadata: metadata({ version: "v5.0.0" })
  });

  assert.throws(() => session.start(), /VERSION_MISMATCH/);
  assert.equal(session.state, "idle");
});

test("disconnect stops packet intake and cleans up owned resources once", () => {
  let closeCalls = 0;
  const session = new ScrcpySession({
    expectedVersion: "v5.0.1",
    metadata: metadata(),
    close: () => { closeCalls += 1; }
  });
  session.start();

  session.disconnect();
  session.disconnect();

  assert.equal(session.state, "closed");
  assert.equal(closeCalls, 1);
  assert.throws(() => session.receive({ id: 1 }), /SESSION_CLOSED/);
});

test("cancel stops late packets and cleans up owned resources once", () => {
  let closeCalls = 0;
  const session = new ScrcpySession({
    expectedVersion: "v5.0.1",
    metadata: metadata(),
    close: () => { closeCalls += 1; }
  });
  session.start();

  session.cancel();
  session.cancel();

  assert.equal(session.state, "cancelled");
  assert.equal(closeCalls, 1);
  assert.throws(() => session.receive({ id: 1 }), /SESSION_CLOSED/);
});
