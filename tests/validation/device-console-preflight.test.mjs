import test from "node:test";
import assert from "node:assert/strict";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { execPath, cwd } from "node:process";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import {
  redact,
  summarizeProbe,
  probeHost,
  runCommand,
  writeReport
} from "../../tools/validation/device-console-preflight.mjs";

test("redacts the supplied home path and an explicit serial field", () => {
  assert.equal(
    redact("C:\\Users\\kai\\SDK serial=ZX1A123456", { home: "C:\\Users\\kai" }),
    "<HOME>\\SDK serial=<DEVICE>"
  );
});

test("keeps redaction from using an empty home path as a global replacement", () => {
  assert.equal(redact("unchanged", { home: "" }), "unchanged");
});

test("summarizes only allowlisted version results", () => {
  assert.deepEqual(
    summarizeProbe({
      id: "adb-version",
      code: 0,
      stdout: "Android Debug Bridge version 1.0.41\nVersion 35.0.2\n",
      stderr: ""
    }),
    {
      id: "adb-version",
      status: "available",
      summary: "版本信息可用",
      version: "Android Debug Bridge version 1.0.41; Version 35.0.2",
      errorCode: null
    }
  );
});

test("does not include stderr or unrecognized probe output in summaries", () => {
  assert.deepEqual(
    summarizeProbe({
      id: "adb-version",
      code: 0,
      stdout: "C:\\Users\\kai\\private output",
      stderr: "serial=ZX1A123456"
    }),
    {
      id: "adb-version",
      status: "failed",
      summary: "版本信息无法识别",
      version: null,
      errorCode: "UNRECOGNIZED_OUTPUT"
    }
  );
});

test("accepts only a numeric Java version and never stores arbitrary quoted output", () => {
  assert.deepEqual(
    summarizeProbe({
      id: "java-version",
      code: 0,
      stdout: 'java version "C:\\Users\\kai\\private"',
      stderr: ""
    }),
    {
      id: "java-version",
      status: "failed",
      summary: "版本信息无法识别",
      version: null,
      errorCode: "UNRECOGNIZED_OUTPUT"
    }
  );
});

test("extracts a numeric Java version from stderr without retaining stderr", () => {
  assert.deepEqual(
    summarizeProbe({
      id: "java-version",
      code: 0,
      stdout: "",
      stderr: 'openjdk version "21.0.5" 2024-10-15\nOpenJDK Runtime Environment\n'
    }),
    {
      id: "java-version",
      status: "available",
      summary: "版本信息可用",
      version: "21.0.5",
      errorCode: null
    }
  );
});

test("does not mark unknown probe IDs available from arbitrary output", () => {
  assert.deepEqual(
    summarizeProbe({
      id: "unknown-probe",
      code: 0,
      stdout: "anything at all",
      stderr: ""
    }),
    {
      id: "unknown-probe",
      status: "failed",
      summary: "版本信息无法识别",
      version: null,
      errorCode: "UNRECOGNIZED_OUTPUT"
    }
  );
});

test("records simctl command success without recording its local path or claiming a version", () => {
  assert.deepEqual(
    summarizeProbe({
      id: "simctl-path",
      code: 0,
      stdout: "/Users/kai/Library/Developer/Xcode/simctl\n"
    }),
    {
      id: "simctl-path",
      status: "available",
      summary: "固定工具探测成功",
      version: null,
      errorCode: null
    }
  );
});

test("extracts only the numeric Xcode version", () => {
  assert.deepEqual(
    summarizeProbe({
      id: "xcode-version",
      code: 0,
      stdout: "Xcode 16.2\nBuild version 16C5032a\n"
    }),
    {
      id: "xcode-version",
      status: "available",
      summary: "版本信息可用",
      version: "16.2",
      errorCode: null
    }
  );
});

test("does not start ADB or infer media/device readiness from tool presence", async () => {
  const report = await probeHost({
    platform: "win32",
    run: async (file, args) => {
      if (file === "adb") {
        assert.deepEqual(args, ["version"]);
      }
      return { code: 0, stdout: "version probe", stderr: "", timedOut: false };
    }
  });
  assert.equal(report.gates.windowsNativeMedia, "not_checked");
  assert.equal(report.gates.macOSIOSDeviceLoop, "not_checked");
  assert.equal(report.host.nodeMajor, Number(process.versions.node.split(".")[0]));
  assert.equal(typeof report.host.osRelease, "string");
});

test("uses only fixed macOS probes and never records the simctl path", async () => {
  const report = await probeHost({
    platform: "darwin",
    run: async (file, args) => {
      if (file === "xcrun") assert.deepEqual(args, ["--find", "simctl"]);
      return {
        code: 0,
        stdout: file === "xcrun" ? "/Users/kai/Library/Developer/Xcode/simctl" : "Xcode 16.0",
        stderr: "",
        timedOut: false
      };
    }
  });
  assert.equal(JSON.stringify(report).includes("/Users/kai"), false);
  assert.equal(report.probes.find(probe => probe.id === "simctl-path").version, null);
  assert.equal(report.gates.macOSIOSDeviceLoop, "not_checked");
});

test("caps combined child output and waits for an output-limited child to close", async () => {
  const result = await runCommand(execPath, [
    "-e",
    "process.stdout.write('x'.repeat(10000)); process.stderr.write('y'.repeat(10000))"
  ], { timeout: 2000, maxBuffer: 128 });
  assert.equal(result.errorCode, "OUTPUT_LIMIT");
  assert.ok(Buffer.byteLength(result.stdout) + Buffer.byteLength(result.stderr) <= 128);
  assert.equal(result.code, null);
});

test("reports timeout only after the owned child closes", async () => {
  const result = await runCommand(execPath, [
    "-e",
    "setInterval(() => {}, 1000)"
  ], { timeout: 50, maxBuffer: 128 });
  assert.equal(result.errorCode, "TIMEOUT");
  assert.equal(result.timedOut, true);
  assert.equal(result.code, null);
});

test("maps a nonexistent executable to missing", async () => {
  const result = await runCommand("device-console-known-missing-command", ["--version"]);
  assert.equal(result.errorCode, "ENOENT");
});

test("returns a bounded error when spawn rejects invalid executable arguments", async () => {
  const result = await runCommand(null, []);
  assert.equal(result.errorCode, "ERR_INVALID_ARG_TYPE");
  assert.equal(result.stdout, "");
  assert.equal(result.stderr, "");
});

test("writes a new JSON report only under evidence/local without overwriting", async () => {
  const root = await mkdtemp(path.join(os.tmpdir(), "device-console-report-"));
  try {
    const report = { schemaVersion: 1 };
    await writeReport(report, "evidence/local/report.json", { root });
    assert.deepEqual(
      JSON.parse(await readFile(path.join(root, "evidence", "local", "report.json"), "utf8")),
      report
    );
    await assert.rejects(
      writeReport(report, "evidence/local/report.json", { root }),
      /exist|EEXIST/i
    );
  } finally {
    await rm(root, { recursive: true, force: true });
  }
});

test("rejects report paths outside evidence/local and non-JSON files", async () => {
  const root = await mkdtemp(path.join(os.tmpdir(), "device-console-path-"));
  try {
    for (const outputPath of [
      "../outside.json",
      "evidence/local-evil/report.json",
      ".env",
      "C:\\outside.json",
      "evidence/local"
    ]) {
      await assert.rejects(writeReport({}, outputPath, { root }), undefined, outputPath);
    }
  } finally {
    await rm(root, { recursive: true, force: true });
  }
});

test("rejects unsupported CLI arguments before running any probes", () => {
  const script = fileURLToPath(new URL("../../tools/validation/device-console-preflight.mjs", import.meta.url));
  const result = spawnSync(execPath, [script, "--unexpected"], {
    cwd: cwd(),
    encoding: "utf8",
    windowsHide: true
  });
  assert.equal(result.status, 2);
  assert.equal(result.stdout, "");
  assert.match(result.stderr, /^Usage:/);
});
