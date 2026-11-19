import test from "node:test";
import assert from "node:assert/strict";
import { ScrcpyPipeline } from "../src/scrcpy/pipeline.mjs";

function pipeline(overrides = {}) {
  return new ScrcpyPipeline({
    expectedVersion: "v5.0.1",
    metadata: {
      version: "v5.0.1",
      deviceName: "Pixel",
      codecId: "h264",
      width: 1080,
      height: 2400,
      rotation: 0
    },
    capacity: 2,
    ...overrides
  });
}

test("feeds encoded packets into the bounded queue in order", () => {
  const subject = pipeline();
  subject.start();

  subject.receive({ id: 1 });
  subject.receive({ id: 2 });

  assert.equal(subject.take().id, 1);
  assert.equal(subject.take().id, 2);
  assert.equal(subject.take(), null);
});

test("propagates backpressure without dropping earlier packets", () => {
  const subject = pipeline();
  subject.start();
  subject.receive({ id: 1 });
  subject.receive({ id: 2 });

  assert.throws(() => subject.receive({ id: 3 }), /QUEUE_FULL/);
  assert.equal(subject.take().id, 1);
  assert.equal(subject.take().id, 2);
});

test("cancel releases active input and rejects later packets", () => {
  const subject = pipeline();
  subject.start();
  subject.keyDown("A");

  const events = subject.cancel();

  assert.deepEqual(events, [
    { type: "keyup", key: "A", reason: "cancel" }
  ]);
  assert.equal(subject.state, "cancelled");
  assert.throws(() => subject.receive({ id: 1 }), /SESSION_CLOSED/);
});
