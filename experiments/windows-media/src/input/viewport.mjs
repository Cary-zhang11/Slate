function invalid(field, message) {
  return Object.assign(new TypeError(`${field}: ${message}`), {
    code: 'INVALID_VIEWPORT_INPUT',
    field,
  });
}

function record(value, field) {
  if (value === null || typeof value !== 'object' || Array.isArray(value)) {
    throw invalid(field, 'must be an object');
  }
}

function number(value, field, { positive = false, integer = false } = {}) {
  if (!Number.isFinite(value)
    || (positive && value <= 0)
    || (integer && !Number.isSafeInteger(value))) {
    throw invalid(field, 'must be a finite number in the supported range');
  }
}

/**
 * Pure offline contain/letterbox mapping; performs no device injection.
 *
 * point and viewport are in the same CSS pixel space. Callers must not apply a
 * devicePixelRatio multiplier to either one independently. This contract is
 * neither a native device-coordinate conversion nor a hardware DPI measurement.
 *
 * video dimensions describe the CURRENT encoded video orientation used for
 * scrcpy touch position. No further inverse rotation is applied here.
 * Content edges are inclusive; floor + clamp maps right/bottom to the last
 * encoded pixel. Letterbox and out-of-viewport points return null.
 * Limiting axes retain their actual CSS viewport lengths instead of rebuilding
 * them from a rounded scale. Pixel conversion multiplies the local CSS offset
 * by the video length before dividing by the content length, avoiding a second
 * division by rounded scale. No epsilon is added to hit tests or floor: genuine
 * black bars and representable points just below integer boundaries stay so.
 * This uses ordinary Number arithmetic for CSS layouts, not arbitrary precision
 * or a guarantee of exact results for every floating-point input.
 *
 * generation and expectedGeneration are required nonnegative safe integers.
 * Invalid arguments throw TypeError with code INVALID_VIEWPORT_INPUT and field;
 * a generation mismatch throws Error with code STALE_VIEWPORT_GENERATION and
 * details containing both generations. Layout changes must advance generation.
 *
 * @returns {{x: number, y: number} | null} Integer encoded-video pixel position.
 */
export function mapViewportPoint(input) {
  record(input, 'input');
  const { point, viewport, video, generation, expectedGeneration } = input;
  for (const [key, value] of Object.entries({ point, viewport, video })) {
    record(value, key);
  }
  for (const [key, value] of Object.entries({ point, viewport })) {
    for (const axis of ['x', 'y']) number(value[axis], `${key}.${axis}`);
  }
  for (const axis of ['width', 'height']) {
    number(viewport[axis], `viewport.${axis}`, { positive: true });
    number(video[axis], `video.${axis}`, { positive: true, integer: true });
  }
  for (const [key, value] of Object.entries({ generation, expectedGeneration })) {
    number(value, key, { integer: true });
    if (value < 0) throw invalid(key, 'must be nonnegative');
  }
  if (!Number.isFinite(viewport.x + viewport.width)
    || !Number.isFinite(viewport.y + viewport.height)) {
    throw invalid('viewport', 'bounds must remain finite');
  }
  if (generation !== expectedGeneration) {
    throw Object.assign(new Error('The viewport generation has changed'), {
      code: 'STALE_VIEWPORT_GENERATION',
      details: { generation, expectedGeneration },
    });
  }

  const widthScale = viewport.width / video.width;
  const heightScale = viewport.height / video.height;
  const scale = Math.min(widthScale, heightScale);
  const width = widthScale <= heightScale
    ? viewport.width : viewport.height * (video.width / video.height);
  const height = heightScale <= widthScale
    ? viewport.height : viewport.width * (video.height / video.width);
  if (!Number.isFinite(scale) || scale <= 0 || width <= 0 || height <= 0) {
    throw invalid('viewport', 'contain scale must be representable');
  }
  const left = viewport.x + (viewport.width - width) / 2;
  const top = viewport.y + (viewport.height - height) / 2;
  if (point.x < viewport.x || point.x > viewport.x + viewport.width
    || point.y < viewport.y || point.y > viewport.y + viewport.height
    || point.x < left || point.x > left + width
    || point.y < top || point.y > top + height) {
    return null;
  }
  return {
    x: Math.max(0, Math.min(video.width - 1,
      Math.floor((point.x - left) * video.width / width))),
    y: Math.max(0, Math.min(video.height - 1,
      Math.floor((point.y - top) * video.height / height))),
  };
}
