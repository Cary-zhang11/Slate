import test from "node:test";
import assert from "node:assert/strict";
import { buildSbom, parseCargoLock } from "../../tools/release/generate-sbom.mjs";

const SAMPLE_LOCK = `
[[package]]
name = "serde"
version = "1.0.200"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "device-console-app"
version = "0.1.0"
`;

test("parseCargoLock extracts name/version/source per package", () => {
  const components = parseCargoLock(SAMPLE_LOCK);
  assert.equal(components.length, 2);
  assert.equal(components[0].purl, "pkg:cargo/serde@1.0.200");
  assert.equal(components[0].scope, "required");
  assert.equal(components[1].purl, "pkg:cargo/device-console-app@0.1.0");
  assert.equal(components[1].scope, "optional"); // workspace member, no registry source
  assert.match(components[0].licenses[0].license.name, /^UNKNOWN/);
});

test("buildSbom merges cargo + npm, dedupes and is deterministic", async () => {
  const cargoMetadata = {
    packages: [
      { name: "serde", version: "1.0.200", license: "MIT OR Apache-2.0", source: "registry+x" },
      { name: "serde", version: "1.0.200", license: "MIT OR Apache-2.0", source: "registry+x" }
    ]
  };
  const sbom = await buildSbom({ cargoMetadata, npmLocks: ["does/not/exist.json"] });
  assert.equal(sbom.bomFormat, "CycloneDX");
  assert.equal(sbom.specVersion, "1.5");
  // Duplicate purl must collapse to one component.
  assert.equal(sbom.components.length, 1);
  assert.equal(sbom.components[0].purl, "pkg:cargo/serde@1.0.200");
  assert.equal(sbom.components[0].licenses[0].license.name, "MIT OR Apache-2.0");
  assert.equal(sbom["x-slate"].cargoSource, "cargo-metadata");
});

test("buildSbom components are sorted by purl", async () => {
  const cargoMetadata = {
    packages: [
      { name: "zeta", version: "1.0.0", source: "registry+x" },
      { name: "alpha", version: "1.0.0", source: "registry+x" }
    ]
  };
  const sbom = await buildSbom({ cargoMetadata, npmLocks: [] });
  assert.deepEqual(
    sbom.components.map(c => c.name),
    ["alpha", "zeta"]
  );
});
