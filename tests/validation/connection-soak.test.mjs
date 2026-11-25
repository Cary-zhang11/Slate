import test from "node:test";
import assert from "node:assert/strict";
import {
  cycleOnce,
  parseArgs,
  percentile,
  redactSerial,
  runSoak,
  summarizeLatency
} from "../../tools/validation/connection-soak.mjs";

test("percentile uses nearest-rank and clamps out-of-range", () => {
  const values = [10, 20, 30, 40, 50];
  assert.equal(percentile(values, 50), 30);
  assert.equal(percentile(values, 95), 50);
  assert.equal(percentile(values, 0), 10);
  assert.equal(percentile([], 50), null);
});

test("summarizeLatency reports count, p50, p95, max and mean", () => {
  const summary = summarizeLatency([100, 200, 300, 400]);
  assert.equal(summary.count, 4);
  assert.equal(summary.p50, 200);
  assert.equal(summary.max, 400);
  assert.equal(summary.mean, 250);
  assert.deepEqual(summarizeLatency([]), { count: 0, p50: null, p95: null, max: null, mean: null });
});

test("parseArgs requires a serial and validates counts", () => {
  assert.throws(() => parseArgs([]), /--serial/);
  assert.throws(() => parseArgs(["--serial", "S1", "--cycles", "0"]), /positive integer/);
  assert.throws(() => parseArgs(["--serial", "S1", "--minutes", "-1"]), /greater than 0/);
  const options = parseArgs(["--serial", "S1", "--cycles", "100", "--watch-process", "app.exe"]);
  assert.equal(options.serial, "S1");
  assert.equal(options.cycles, 100);
  assert.equal(options.watchProcess, "app.exe");
});

test("redactSerial never leaks the device serial", () => {
  assert.equal(redactSerial("AN2FUT1B24002507"), "<DEVICE>");
  assert.equal(redactSerial(""), "<DEVICE>");
  assert.equal(redactSerial(undefined), "<DEVICE>");
});

test("cycleOnce succeeds when get-state reports device", async () => {
  const run = async (_file, args) => {
    if (args.includes("get-state")) return { code: 0, stdout: "device\n", stderr: "" };
    return { code: 0, stdout: "", stderr: "" };
  };
  const outcome = await cycleOnce("S1", { run, timeout: 2000 });
  assert.equal(outcome.ok, true);
  assert.equal(outcome.state, "device");
});

test("runSoak passes when every cycle reconnects", async () => {
  const run = async (_file, args) => {
    if (args.includes("get-state")) return { code: 0, stdout: "device\n", stderr: "" };
    return { code: 0, stdout: "", stderr: "" };
  };
  const report = await runSoak(
    { serial: "S1", cycles: 3, minutes: null, intervalMs: 0, timeoutMs: 2000, watchProcess: null },
    { run, sleep: async () => {} }
  );
  assert.equal(report.totalCycles, 3);
  assert.equal(report.failed, 0);
  assert.equal(report.pass, true);
  assert.equal(report.latency.count, 3);
});

test("runSoak fails when the device never returns", async () => {
  const run = async (_file, args) => {
    if (args.includes("get-state")) return { code: 0, stdout: "offline\n", stderr: "" };
    return { code: 0, stdout: "", stderr: "" };
  };
  const report = await runSoak(
    { serial: "S1", cycles: 1, minutes: null, intervalMs: 0, timeoutMs: 300, watchProcess: null },
    { run, sleep: async () => {} }
  );
  assert.equal(report.failed, 1);
  assert.equal(report.pass, false);
});

test("duration mode stops once the clock passes the deadline", async () => {
  let t = 0;
  const now = () => {
    const value = t;
    t += 30_000; // 30s per observation → a 1-minute soak ends after a few cycles
    return value;
  };
  const run = async (_file, args) => {
    if (args.includes("get-state")) return { code: 0, stdout: "device\n", stderr: "" };
    return { code: 0, stdout: "", stderr: "" };
  };
  const report = await runSoak(
    { serial: "S1", cycles: null, minutes: 1, intervalMs: 0, timeoutMs: 2000, watchProcess: null },
    { run, now, sleep: async () => {} }
  );
  assert.equal(report.config.mode, "duration");
  assert.ok(report.totalCycles > 0);
  assert.equal(report.pass, true);
});
