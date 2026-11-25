// Generate a CycloneDX 1.5 SBOM from the real dependency graph.
//
// Sources:
//   - `cargo metadata` (full graph, so registry crates with their license
//     fields are included — `--no-deps` would only show workspace members).
//   - lockfile(s) under apps/* (npm transitive dependencies).
//
// Output is deterministic (sorted components) so a diff is meaningful and a
// CI check can detect unreviewed dependency changes.

import { spawn } from "node:child_process";
import { readFile, writeFile, mkdir } from "node:fs/promises";
import path from "node:path";
import { pathToFileURL } from "node:url";

const APP_NAME = "Device Console";
const APP_VERSION = "0.1.0";

function runCapture(file, args, { cwd = process.cwd(), timeoutMs = 120_000 } = {}) {
  return new Promise((resolve, reject) => {
    const child = spawn(file, args, { cwd, shell: false, windowsHide: true });
    let stdout = "";
    let stderr = "";
    const timer = setTimeout(() => {
      child.kill();
      reject(new Error(`${file} timed out after ${timeoutMs}ms`));
    }, timeoutMs);
    child.stdout.on("data", chunk => {
      stdout += chunk.toString("utf8");
    });
    child.stderr.on("data", chunk => {
      stderr += chunk.toString("utf8");
    });
    child.on("error", error => {
      clearTimeout(timer);
      reject(error);
    });
    child.on("close", code => {
      clearTimeout(timer);
      if (code === 0) resolve({ stdout, stderr });
      else reject(new Error(`${file} exited ${code}: ${stderr.slice(0, 400)}`));
    });
  });
}

function cargoComponent(pkg) {
  const purl = `pkg:cargo/${pkg.name}@${pkg.version}`;
  const component = {
    type: "library",
    name: pkg.name,
    version: pkg.version,
    purl,
    scope: pkg.source ? "required" : "optional"
  };
  if (pkg.license) {
    component.licenses = [{ license: { name: pkg.license } }];
  } else {
    component.licenses = [{ license: { name: "UNKNOWN" } }];
  }
  return component;
}

function npmComponents(lock) {
  const packages = lock?.packages ?? {};
  const components = [];
  for (const [key, meta] of Object.entries(packages)) {
    if (!key || key === "") continue; // the root project entry
    if (!meta?.version) continue;
    const name = meta.name ?? key.replace(/^.*node_modules\//, "");
    const purl = `pkg:npm/${name.replace(/^@/, "%40")}@${meta.version}`;
    components.push({
      type: "library",
      name,
      version: meta.version,
      purl,
      scope: meta.dev ? "excluded" : "required",
      licenses: [{ license: { name: meta.license ?? "UNKNOWN" } }]
    });
  }
  return components;
}

/** Parse `Cargo.lock` for the pinned inventory when registry metadata is offline. */
export function parseCargoLock(lockText) {
  const components = [];
  let name = null;
  let version = null;
  let source = null;
  const flush = () => {
    if (name && version) {
      components.push({
        type: "library",
        name,
        version,
        purl: `pkg:cargo/${name}@${version}`,
        scope: source && source.includes("crates.io") ? "required" : "optional",
        licenses: [{ license: { name: "UNKNOWN (resolve via cargo metadata with registry access)" } }]
      });
    }
    name = null;
    version = null;
    source = null;
  };
  for (const rawLine of lockText.split("\n")) {
    const line = rawLine.trim();
    if (line === "[[package]]") flush();
    const match = line.match(/^(name|version|source)\s*=\s*"(.*)"$/);
    if (match) {
      if (match[1] === "name") name = match[2];
      if (match[1] === "version") version = match[2];
      if (match[1] === "source") source = match[2];
    }
  }
  flush();
  return components;
}

/**
 * Build the SBOM. Prefers `cargo metadata --offline` (has license fields when
 * the crate cache is complete); falls back to `Cargo.lock`, which always pins
 * the exact build graph but carries no license, so those entries are marked
 * UNKNOWN rather than guessed.
 */
export async function buildSbom({ root = process.cwd(), cargoMetadata, npmLocks } = {}) {
  let cargoEntries = [];
  let cargoSource = "cargo-metadata";
  if (cargoMetadata) {
    cargoEntries = (cargoMetadata.packages ?? []).map(cargoComponent);
  } else {
    try {
      const { stdout } = await runCapture(
        "cargo",
        ["metadata", "--format-version", "1", "--offline"],
        { cwd: root, timeoutMs: 30_000 }
      );
      cargoEntries = (JSON.parse(stdout).packages ?? []).map(cargoComponent);
    } catch {
      cargoSource = "cargo-lock";
      const lockText = await readFile(path.join(root, "Cargo.lock"), "utf8");
      cargoEntries = parseCargoLock(lockText);
    }
  }
  const lockPaths = npmLocks ?? ["apps/desktop/package-lock.json"].map(p => path.join(root, p));

  const components = new Map();
  for (const component of cargoEntries) {
    components.set(component.purl, component);
  }
  for (const lockPath of lockPaths) {
    let lock;
    try {
      lock = JSON.parse(await readFile(lockPath, "utf8"));
    } catch {
      continue;
    }
    for (const component of npmComponents(lock)) {
      components.set(component.purl, component);
    }
  }

  const sorted = [...components.values()].sort((a, b) =>
    a.purl < b.purl ? -1 : a.purl > b.purl ? 1 : 0
  );
  const unknown = sorted.filter(component =>
    component.licenses?.some(license => /^UNKNOWN/.test(license.license?.name ?? ""))
  );

  return {
    bomFormat: "CycloneDX",
    specVersion: "1.5",
    version: 1,
    metadata: {
      timestamp: new Date().toISOString(),
      tools: [{ vendor: "slate", name: "generate-sbom", version: "1" }],
      component: {
        type: "application",
        name: APP_NAME,
        version: APP_VERSION,
        purl: `pkg:generic/${APP_NAME.replace(/\s+/g, "-").toLowerCase()}@${APP_VERSION}`
      }
    },
    components: sorted,
    "x-slate": {
      cargoSource,
      cargoComponents: cargoEntries.length,
      npmLocks: lockPaths.length,
      totalComponents: sorted.length,
      unknownLicenseCount: unknown.length
    }
  };
}

export async function main(argv = process.argv.slice(2)) {
  let output = path.join("docs", "compliance", "sbom.cdx.json");
  for (let i = 0; i < argv.length; i += 1) {
    if (argv[i] === "--output" && argv[i + 1]) {
      output = argv[i + 1];
      i += 1;
    }
  }
  const sbom = await buildSbom();
  const target = path.resolve(process.cwd(), output);
  await mkdir(path.dirname(target), { recursive: true });
  await writeFile(target, `${JSON.stringify(sbom, null, 2)}\n`, "utf8");
  process.stdout.write(
    `SBOM written to ${output}: ${sbom.components.length} components, ` +
      `${sbom["x-slate"].unknownLicenseCount} without a declared license\n`
  );
  return sbom;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  await main();
}
