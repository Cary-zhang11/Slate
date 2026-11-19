const SUPPORTED_CODECS = new Set(["h264", "h265", "av1", "vp8", "vp9"]);

function fail(code, message) {
  const error = new Error(`${code}: ${message}`);
  error.code = code;
  throw error;
}

export function assertStreamMetadata(metadata, expectedVersion) {
  if (!metadata || metadata.version !== expectedVersion) {
    fail("VERSION_MISMATCH", "stream metadata must match the pinned scrcpy version");
  }

  if (!SUPPORTED_CODECS.has(metadata.codecId)) {
    fail("UNSUPPORTED_CODEC", "stream metadata uses an undocumented codec id");
  }

  if (!Number.isSafeInteger(metadata.width) || metadata.width <= 0 || !Number.isSafeInteger(metadata.height) || metadata.height <= 0) {
    fail("INVALID_DIMENSIONS", "stream metadata requires positive integer dimensions");
  }

  if (![0, 90, 180, 270].includes(metadata.rotation)) {
    fail("INVALID_ROTATION", "stream metadata rotation must be a quarter turn");
  }

  return metadata;
}
