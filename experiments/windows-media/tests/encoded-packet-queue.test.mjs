import test from "node:test";
import assert from "node:assert/strict";
import { EncodedPacketQueue } from "../src/scrcpy/encoded-packet-queue.mjs";

test("returns encoded packets in the original order", () => {
  const queue = new EncodedPacketQueue(3);
  const keyframe = { id: "key", keyframe: true };
  const delta = { id: "delta", keyframe: false };

  queue.offer(keyframe);
  queue.offer(delta);

  assert.equal(queue.take(), keyframe);
  assert.equal(queue.take(), delta);
  assert.equal(queue.take(), null);
});

test("refuses to overflow instead of dropping dependent encoded packets", () => {
  const queue = new EncodedPacketQueue(2);
  queue.offer({ id: 1, keyframe: true });
  queue.offer({ id: 2, keyframe: false });

  assert.throws(
    () => queue.offer({ id: 3, keyframe: false }),
    /QUEUE_FULL/
  );
  assert.equal(queue.take().id, 1);
  assert.equal(queue.take().id, 2);
});

test("rejects a non-positive queue capacity", () => {
  assert.throws(
    () => new EncodedPacketQueue(0),
    /INVALID_CAPACITY/
  );
});
