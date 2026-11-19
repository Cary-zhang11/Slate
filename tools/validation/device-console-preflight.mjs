import { spawn } from "node:child_process";
import { mkdir, writeFile } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const WINDOWS_PROBES = [
  { id: "adb-version", file: "adb", args: ["version"] },
  { id: "java-version", file: "java", args: ["-version"] }
];

const MACOS_PROBES = [
  ...WINDOWS_PROBES,
  { id: "xcode-version", file: "xcodebuild", args: ["-version"] },
  { id: "simctl-path", file: "xcrun", args: ["--find", "simctl"] }
];

export function redact(text, { home } = {}) {
  let result = String(text);
  if (home) {
    result = result.replaceAll(home, "<HOME>");
  }
  result = result.replace(/\b[A-Z0-9._%+-]+@[A-Z0-9.-]+\.[A-Z]{2,}\b/gi, "<EMAIL>");
  return result.replace(/(\bserial\s*=\s*)[^\s,;]+/gi, "$1<DEVICE>");
}

function extractVersion(id, stdout, stderr = "") {
  const text = `${stdout}\n${stderr}`;
  if (id === "adb-version") {
    const bridge = text.match(/Android Debug Bridge version \d+\.\d+\.\d+/);
    const version = text.match(/\bVersion \d+(?:\.\d+){1,3}\b/);
    return [bridge?.[0], version?.[0]].filter(Boolean).join("; ");
  }
  if (id === "java-version") {
    return text.match(/version "((?:1\.)?\d+(?:\.\d+)*(?:_[0-9]+)?(?:[-+][A-Za-z0-9._-]+)?)"/)?.[1] ?? "";
  }
  if (id === "xcode-version") {
    return text.match(/\bXcode ([0-9]+(?:\.[0-9]+){1,3})\b/)?.[1] ?? "";
  }
  if (id === "simctl-path") {
    return text.trim() ? "success" : "";
  }
  return "";
}

export function summarizeProbe({ id, code, stdout = "", stderr = "", errorCode = null, timedOut = false }) {
  if (errorCode === "ENOENT") {
    return { id, status: "missing", summary: "未安装", version: null, errorCode };
  }
  if (errorCode || timedOut || code !== 0) {
    return {
      id,
      status: "failed",
      summary: "探测失败",
      version: null,
      errorCode: errorCode ?? (timedOut ? "TIMEOUT" : `EXIT_${code}`)
    };
  }

  const version = extractVersion(id, stdout, stderr);
  if (!version) {
    return { id, status: "failed", summary: "版本信息无法识别", version: null, errorCode: "UNRECOGNIZED_OUTPUT" };
  }
  if (id === "simctl-path") {
    return { id, status: "available", summary: "固定工具探测成功", version: null, errorCode: null };
  }
  return { id, status: "available", summary: "版本信息可用", version, errorCode: null };
}

export async function runCommand(file, args, { timeout = 5000, maxBuffer = 32768 } = {}) {
  return new Promise(resolve => {
    let child;
    let stdout = "";
    let stderr = "";
    let bytes = 0;
    let errorCode = null;
    let timedOut = false;
    let settled = false;
    let timer;

    const finish = result => {
      if (settled) return;
      settled = true;
      if (timer) clearTimeout(timer);
      resolve({ code: null, stdout, stderr, errorCode, timedOut, ...result });
    };

    try {
      child = spawn(file, args, {
        shell: false,
        windowsHide: true,
        stdio: ["ignore", "pipe", "pipe"]
      });
    } catch (error) {
      finish({ errorCode: error.code ?? "SPAWN_ERROR" });
      return;
    }

    timer = setTimeout(() => {
      timedOut = true;
      errorCode = "TIMEOUT";
      child.kill();
    }, timeout);

    const collect = (target, chunk) => {
      const remaining = Math.max(0, maxBuffer - bytes);
      const kept = chunk.subarray(0, remaining);
      bytes += kept.length;
      if (target === "stdout") stdout += kept.toString("utf8");
      else stderr += kept.toString("utf8");
      if (chunk.length > remaining && !errorCode) {
        errorCode = "OUTPUT_LIMIT";
        child.kill();
      }
    };

    child.stdout.on("data", chunk => collect("stdout", chunk));
    child.stderr.on("data", chunk => collect("stderr", chunk));
    child.on("error", error => {
      errorCode = error.code ?? "SPAWN_ERROR";
    });
    child.on("close", code => finish({ code }));
  });
}

export async function probeHost({ platform = process.platform, run = runCommand } = {}) {
  const probes = platform === "darwin" ? MACOS_PROBES : WINDOWS_PROBES;
  const results = [];
  for (const probe of probes) {
    const result = await run(probe.file, probe.args, { timeout: 5000, maxBuffer: 32768 });
    results.push(summarizeProbe({ id: probe.id, ...result }));
  }

  return {
    schemaVersion: 1,
    generatedAt: new Date().toISOString(),
    host: {
      platform,
      architecture: os.arch(),
      osRelease: os.release(),
      nodeMajor: Number(process.versions.node.split(".")[0])
    },
    probes: results,
    gates: {
      windowsNativeMedia: "not_checked",
      windowsAdbCoexistence: "not_checked",
      macOSIOSDeviceLoop: "not_checked",
      productBuild: "not_checked"
    }
  };
}

export async function writeReport(report, outputPath, { root = process.cwd() } = {}) {
  const base = path.resolve(root, "evidence", "local");
  if (!outputPath || path.isAbsolute(outputPath)) {
    throw new Error("Report path must be relative to evidence/local/");
  }
  const target = path.resolve(root, outputPath);
  const relative = path.relative(base, target);
  if (!relative || relative === ".." || relative.startsWith(`..${path.sep}`) || path.isAbsolute(relative)) {
    throw new Error("Report path must be under evidence/local/");
  }
  if (path.extname(target).toLowerCase() !== ".json") {
    throw new Error("Report path must end in .json");
  }
  await mkdir(path.dirname(target), { recursive: true });
  await writeFile(target, `${JSON.stringify(report, null, 2)}\n`, {
    encoding: "utf8",
    flag: "wx"
  });
}

function parseArguments(args) {
  if (args.length === 0) return null;
  if (args.length !== 2 || args[0] !== "--output") {
    throw new Error("Usage: device-console-preflight [--output evidence/local/<name>.json]");
  }
  if (!args[1].startsWith("evidence/local/") || !args[1].endsWith(".json")) {
    throw new Error("Usage: device-console-preflight [--output evidence/local/<name>.json]");
  }
  return args[1];
}

async function main() {
  let outputPath;
  try {
    outputPath = parseArguments(process.argv.slice(2));
  } catch (error) {
    process.stderr.write(`${error.message}\n`);
    process.exitCode = 2;
    return;
  }

  const report = await probeHost();
  if (outputPath) {
    await writeReport(report, outputPath);
  } else {
    process.stdout.write(`${JSON.stringify(report, null, 2)}\n`);
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  await main();
}
