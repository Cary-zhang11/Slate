import test from "node:test";
import assert from "node:assert/strict";
import * as media from "../src/media/latest-frame.mjs";

function frame(id, released) {
  return { id, release() { released.push(id); } };
}

test("takes no frame before any frame is decoded", () => {
  assert.equal(typeof media.LatestFrameMailbox, "function");
  const mailbox = new media.LatestFrameMailbox();
  assert.equal(mailbox.take(), null);
});

test("retains only the newest decoded frame and releases its predecessor", () => {
  const released = [];
  const mailbox = new media.LatestFrameMailbox();
  mailbox.offer(frame("old", released));
  const latest = frame("latest", released);
  mailbox.offer(latest);
  assert.deepEqual(released, ["old"]);
  assert.equal(mailbox.take(), latest);
  assert.equal(mailbox.take(), null);
});

test("transfers taken frame ownership to the presenter", () => {
  const released = [];
  const mailbox = new media.LatestFrameMailbox();
  const presented = frame("presented", released);
  mailbox.offer(presented);
  assert.equal(mailbox.take(), presented);
  mailbox.offer(frame("pending", released));
  mailbox.close();
  assert.deepEqual(released, ["pending"]);
  presented.release();
  assert.deepEqual(released, ["pending", "presented"]);
});

test("closing twice releases a pending frame once", () => {
  const released = [];
  const mailbox = new media.LatestFrameMailbox();
  mailbox.offer(frame("pending", released));
  mailbox.close();
  mailbox.close();
  assert.equal(mailbox.take(), null);
  assert.deepEqual(released, ["pending"]);
});

test("releases late decoded frames immediately after close", () => {
  const released = [];
  const mailbox = new media.LatestFrameMailbox();
  mailbox.close();
  mailbox.offer(frame("late", released));
  assert.equal(mailbox.take(), null);
  assert.deepEqual(released, ["late"]);
});
