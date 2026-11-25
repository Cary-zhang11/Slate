// Connection-cycle / long-soak harness.
//
// Exercises the real adb link, not a mock:
//   1. `adb -s <serial> reconnect` cycles the device connection.
//   2. Poll `adb -s <serial> get-state` until the device is back ("device").
//   3. Optionally sample a host process working set to catch leaks over time.
//
// Two modes:
//   --cycles N        run exactly N cycles (acceptance: 100).
//   --minutes M       keep cycling for M minutes (acceptance: 120).
//
// The summary reports failures, per-cycle latency p50/p95/max and, when a
// process is watched, its start/end/peak memory. Exit code is non-zero if any
// cycle failed, so CI treats a flaky link as red rather than "eventually green".

import { spawn } from "node:child_process";

const DEFAULT_TIMEOUT_MS = 15000;
const DEFAULT_INTERVAL_MS = 500;

/** Run a command, never throwing on non-zero exit. */
export function runCommand(file, args, { timeout = DEFAULT_TIMEOUT_MS } = {}) {
  return new Promise(resolve => {
    let stdout = "";
    let stderr = "";
    let settled = false;
    let timer;
    let child;
    const finish = result => {
      if (settled) return;
      settled = true;
      if (timer) clearTimeout(timer);
      resolve({ stdout, stderr, ...result });
    };
    try {
      child = spawn(file, args, { shell: false, windowsHide: true, stdio: ["ignore", "pipe", "pipe"] });
    } catch (error) {
      finish({ code: null, errorCode: error.code ?? "SPAWN_ERROR" });
      return;
    }
    timer = setTimeout(() => {
      try {
        child.kill();
      } catch {
        /* ignore */
      }
      finish({ code: null, errorCode: "TIMEOUT" });
    }, timeout);
    child.stdout.on("data", chunk => {
      stdout += chunk.toString("utf8");
    });
    child.stderr.on("data", chunk => {
      stderr += chunk.toString("utf8");
    });
    child.on("error", error => finish({ code: null, errorCode: error.code ?? "SPAWN_ERROR" }));
    child.on("close", code => finish({ code }));
  });
}

/** Nearest-rank percentile over numeric samples (0..100). */
export function percentile(values, p) {
  if (values.length === 0) return null;
  const sorted = [...values].sort((a, b) => a - b);
  const rank = Math.ceil((p / 100) * sorted.length) - 1;
  return sorted[Math.min(Math.max(rank, 0), sorted.length - 1)];
}

export function summarizeLatency(samples) {
  const valid = samples.filter(value => Number.isFinite(value));
  if (valid.length === 0) return { count: 0, p50: null, p95: null, max: null, mean: null };
  const sum = valid.reduce((total, value) => total + value, 0);
  return {
    count: valid.length,
    p50: percentile(valid, 50),
    p95: percentile(valid, 95),
    max: Math.max(...valid),
    mean: Math.round(sum / valid.length)
  };
}

/** One connect/disconnect cycle: reconnect, then wait for state=device. */
export async function cycleOnce(serial, { run = runCommand, timeout = DEFAULT_TIMEOUT_MS } = {}) {
  const startedAt = Date.now();
  await run("adb", ["-s", serial, "reconnect"], { timeout });
  // Poll until the device reports "device"; "offline"/"unknown" means not ready.
  const deadline = Date.now() + timeout;
  let state = "";
  while (Date.now() < deadline) {
    const result = await run("adb", ["-s", serial, "get-state"], { timeout: 5000 });
    state = (result.stdout ?? "").trim();
    if (state === "device") {
      return { ok: true, latencyMs: Date.now() - startedAt, state };
    }
    await new Promise(resolve => setTimeout(resolve, 200));
  }
  return { ok: false, latencyMs: Date.now() - startedAt, state: state || "unknown" };
}

/** Sample a process working set via tasklist (Windows) — best effort. */
async function sampleMemoryMb(processName, run) {
  const result = await run("tasklist", ["/FI", `IMAGENAME eq ${processName}`, "/FO", "CSV", "/NH"], {
    timeout: 5000
  });
  const text = result.stdout ?? "";
  const match = text.match(/"([^"]+)","[^"]+","[^"]+","([^"]+)"/);
  if (!match) return null;
  // tasklist reports "1,234 K" — strip separators, convert to MB.
  const kb = Number(match[2].replace(/[^0-9]/g, ""));
  return Number.isFinite(kb) && kb > 0 ? Math.round(kb / 1024) : null;
}

export function parseArgs(argv) {
  const options = {
    serial: null,
    cycles: 100,
    minutes: null,
    intervalMs: DEFAULT_INTERVAL_MS,
    timeoutMs: DEFAULT_TIMEOUT_MS,
    watchProcess: null,
    output: null
  };
  for (let i = 0; i < argv.length; i += 1) {
    const flag = argv[i];
    const value = argv[i + 1];
    switch (flag) {
      case "--serial":
        options.serial = value;
        i += 1;
        break;
      case "--cycles":
        options.cycles = Number(value);
        i += 1;
        break;
      case "--minutes":
        options.minutes = Number(value);
        i += 1;
        break;
      case "--interval":
        options.intervalMs = Number(value);
        i += 1;
        break;
      case "--timeout":
        options.timeoutMs = Number(value);
        i += 1;
        break;
      case "--watch-process":
        options.watchProcess = value;
        i += 1;
        break;
      case "--output":
        options.output = value;
        i += 1;
        break;
      default:
        throw new Error(`unknown flag: ${flag}`);
    }
  }
  if (!options.serial) throw new Error("--serial <serial> is required");
  if (options.minutes == null && (!Number.isInteger(options.cycles) || options.cycles <= 0)) {
    throw new Error("--cycles must be a positive integer (or use --minutes)");
  }
  if (options.minutes != null && !(options.minutes > 0)) {
    throw new Error("--minutes must be greater than 0");
  }
  return options;
}

/** Drive the cycles and build the report. */
export async function runSoak(options, deps = {}) {
  const run = deps.run ?? runCommand;
  const now = deps.now ?? Date.now;
  const sleep = deps.sleep ?? (ms => new Promise(resolve => setTimeout(resolve, ms)));
  const { serial, intervalMs, timeoutMs, watchProcess } = options;
  const startedAt = now();
  const deadline = options.minutes != null ? startedAt + options.minutes * 60_000 : null;
  const maxCycles = options.minutes != null ? Number.POSITIVE_INFINITY : options.cycles;

  const cycles = [];
  const latencies = [];
  let memoryStart = null;
  let memoryPeak = null;

  if (watchProcess) {
    memoryStart = await sampleMemoryMb(watchProcess, run);
    memoryPeak = memoryStart;
  }

  let index = 0;
  while (index < maxCycles && (deadline == null || now() < deadline)) {
    index += 1;
    const outcome = await cycleOnce(serial, { run, timeout: timeoutMs });
    cycles.push({ index, ...outcome });
    if (Number.isFinite(outcome.latencyMs)) latencies.push(outcome.latencyMs);
    if (watchProcess) {
      const mem = await sampleMemoryMb(watchProcess, run);
      if (mem != null) memoryPeak = memoryPeak == null ? mem : Math.max(memoryPeak, mem);
    }
    if (intervalMs > 0) await sleep(intervalMs);
  }

  const failures = cycles.filter(cycle => !cycle.ok);
  const memoryEnd = watchProcess ? await sampleMemoryMb(watchProcess, run) : null;
  return {
    schema: "slate.evidence.connection-soak/1",
    generatedAt: new Date(startedAt).toISOString(),
    host: { platform: process.platform, arch: process.arch, node: process.versions.node },
    config: {
      serial: redactSerial(serial),
      mode: options.minutes != null ? "duration" : "cycles",
      cyclesRequested: options.minutes != null ? null : options.cycles,
      minutesRequested: options.minutes,
      intervalMs,
      timeoutMs,
      watchProcess
    },
    totalCycles: cycles.length,
    ok: cycles.length - failures.length,
    failed: failures.length,
    failures,
    latency: summarizeLatency(latencies),
    memoryMb: watchProcess
      ? { start: memoryStart, end: memoryEnd, peak: memoryPeak }
      : null,
    elapsedMs: now() - startedAt,
    pass: failures.length === 0 && cycles.length > 0
  };
}

export function redactSerial(serial) {
  if (typeof serial !== "string" || serial.length === 0) return "<DEVICE>";
  return "<DEVICE>";
}

async function writeOutput(report, output, { root = process.cwd() } = {}) {
  const path = await import("node:path");
  const fs = await import("node:fs/promises");
  const base = path.resolve(root, "evidence", "local");
  const target = path.resolve(root, output);
  const relative = path.relative(base, target);
  if (!relative || relative === ".." || relative.startsWith(`..${path.sep}`) || path.isAbsolute(relative)) {
    throw new Error("--output must be under evidence/local/");
  }
  if (path.extname(target).toLowerCase() !== ".json") {
    throw new Error("--output must end in .json");
  }
  await fs.mkdir(path.dirname(target), { recursive: true });
  await fs.writeFile(target, `${JSON.stringify(report, null, 2)}\n`, "utf8");
}

async function main() {
  let options;
  try {
    options = parseArgs(process.argv.slice(2));
  } catch (error) {
    process.stderr.write(`${error.message}\n`);
    process.exitCode = 2;
    return;
  }
  const report = await runSoak(options);
  if (options.output) {
    await writeOutput(report, options.output);
  }
  process.stdout.write(`${JSON.stringify(report, null, 2)}\n`);
  if (!report.pass) process.exitCode = 1;
}

if (process.argv[1] && import.meta.url === (await import("node:url")).pathToFileURL(process.argv[1]).href) {
  await main();
}
