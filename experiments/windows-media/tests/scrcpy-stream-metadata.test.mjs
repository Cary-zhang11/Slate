import test from "node:test";
import assert from "node:assert/strict";
import { assertStreamMetadata } from "../src/scrcpy/stream-metadata.mjs";

test("rejects stream metadata from a different scrcpy version", () => {
  const metadata = {
    version: "v5.0.0",
    deviceName: "Pixel",
    codecId: "h264",
    width: 1080,
    height: 2400,
    rotation: 0
  };

  assert.throws(
    () => assertStreamMetadata(metadata, "v5.0.1"),
    /VERSION_MISMATCH/
  );
});

test("rejects an undocumented video codec id", () => {
  const metadata = {
    version: "v5.0.1",
    deviceName: "Pixel",
    codecId: "av99",
    width: 1080,
    height: 2400,
    rotation: 0
  };

  assert.throws(
    () => assertStreamMetadata(metadata, "v5.0.1"),
    /UNSUPPORTED_CODEC/
  );
});

test("rejects non-positive video dimensions", () => {
  const metadata = {
    version: "v5.0.1",
    deviceName: "Pixel",
    codecId: "h264",
    width: 0,
    height: 2400,
    rotation: 0
  };

  assert.throws(
    () => assertStreamMetadata(metadata, "v5.0.1"),
    /INVALID_DIMENSIONS/
  );
});

test("rejects a rotation that is not a quarter turn", () => {
  const metadata = {
    version: "v5.0.1",
    deviceName: "Pixel",
    codecId: "h264",
    width: 1080,
    height: 2400,
    rotation: 45
  };

  assert.throws(
    () => assertStreamMetadata(metadata, "v5.0.1"),
    /INVALID_ROTATION/
  );
});
