import test from "node:test";
import assert from "node:assert/strict";
import { PacketStream } from "../src/scrcpy/packet-stream.mjs";

test("emits a packet only after its end marker", () => {
  const stream = new PacketStream();

  assert.equal(stream.push({ type: "packet-start", keyframe: true }), null);
  assert.equal(stream.push({ type: "payload", data: [1, 2] }), null);
  assert.deepEqual(
    stream.push({ type: "packet-end" }),
    { keyframe: true, data: [1, 2] }
  );
});

test("rejects an end marker without a packet start", () => {
  const stream = new PacketStream();

  assert.throws(
    () => stream.push({ type: "packet-end" }),
    /INCOMPLETE_PACKET/
  );
});

test("rejects a delta packet before any keyframe", () => {
  const stream = new PacketStream();
  stream.push({ type: "packet-start", keyframe: false });
  stream.push({ type: "payload", data: [9] });

  assert.throws(
    () => stream.push({ type: "packet-end" }),
    /KEYFRAME_REQUIRED/
  );
});

test("accepts delta packets after a keyframe", () => {
  const stream = new PacketStream();
  stream.push({ type: "packet-start", keyframe: true });
  stream.push({ type: "payload", data: [1] });
  stream.push({ type: "packet-end" });

  stream.push({ type: "packet-start", keyframe: false });
  stream.push({ type: "payload", data: [2] });
  const delta = stream.push({ type: "packet-end" });

  assert.deepEqual(delta, { keyframe: false, data: [2] });
});
