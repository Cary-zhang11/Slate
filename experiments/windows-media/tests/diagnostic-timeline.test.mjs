import test from "node:test";
import assert from "node:assert/strict";
import { DiagnosticTimeline } from "../src/media/diagnostic-timeline.mjs";

test("marks events with a monotonic host clock and frozen data", () => {
  const timeline = new DiagnosticTimeline({ now: () => 100 });
  const event = timeline.mark("scenario-start", { name: "scroll" });

  assert.equal(event.seq, 1);
  assert.equal(event.hostTime, 100);
  assert.equal(event.type, "scenario-start");
  assert.deepEqual(event.data, { name: "scroll" });
  assert.ok(Object.isFrozen(event));
});

test("computes duration from host time only", () => {
  const times = [100, 115, 140];
  const timeline = new DiagnosticTimeline({ now: () => times.shift() });

  const start = timeline.mark("capture-start");
  timeline.mark("frame");
  const end = timeline.mark("capture-end");

  assert.equal(timeline.duration(start.seq, end.seq), 40);
});

test("rejects a non-monotonic host clock", () => {
  const times = [200, 100];
  const timeline = new DiagnosticTimeline({ now: () => times.shift() });

  timeline.mark("first");

  assert.throws(
    () => timeline.mark("second"),
    /NON_MONOTONIC_CLOCK/
  );
});

test("returns an inclusive sequence segment", () => {
  const times = [1, 2, 3, 4];
  const timeline = new DiagnosticTimeline({ now: () => times.shift() });

  timeline.mark("a");
  const from = timeline.mark("b");
  timeline.mark("c");
  const to = timeline.mark("d");

  assert.deepEqual(
    timeline.segment(from.seq, to.seq).map(event => event.type),
    ["b", "c", "d"]
  );
});
