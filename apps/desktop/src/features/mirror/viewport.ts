//! CSS-viewport → encoded-video pixel mapping, migrated from the Rust contract
//! `crates/domain/src/viewport.rs` and the Node offline contract. Contain/
//! letterbox aware; points in black bars return null.

export interface Point {
  x: number;
  y: number;
}

export interface ViewportRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface VideoSize {
  width: number;
  height: number;
}

export function mapViewportPoint(
  point: Point,
  viewport: ViewportRect,
  video: VideoSize,
  generation: number,
  expectedGeneration: number,
): Point | null {
  if (generation !== expectedGeneration) {
    throw new Error(`STALE_VIEWPORT_GENERATION: ${generation} vs ${expectedGeneration}`);
  }
  const finite = [point.x, point.y, viewport.x, viewport.y, viewport.width, viewport.height];
  if (finite.some(value => !Number.isFinite(value)) || viewport.width <= 0 || viewport.height <= 0 || video.width <= 0 || video.height <= 0) {
    throw new Error("INVALID_VIEWPORT_INPUT");
  }
  const widthScale = viewport.width / video.width;
  const heightScale = viewport.height / video.height;
  const scale = Math.min(widthScale, heightScale);
  const width = widthScale <= heightScale ? viewport.width : viewport.height * (video.width / video.height);
  const height = heightScale <= widthScale ? viewport.height : viewport.width * (video.height / video.width);
  if (!Number.isFinite(scale) || scale <= 0 || width <= 0 || height <= 0) {
    throw new Error("INVALID_VIEWPORT_INPUT");
  }
  const left = viewport.x + (viewport.width - width) / 2;
  const top = viewport.y + (viewport.height - height) / 2;
  const outside =
    point.x < viewport.x || point.x > viewport.x + viewport.width ||
    point.y < viewport.y || point.y > viewport.y + viewport.height ||
    point.x < left || point.x > left + width ||
    point.y < top || point.y > top + height;
  if (outside) return null;
  const x = Math.max(0, Math.min(video.width - 1, Math.floor((point.x - left) * video.width / width)));
  const y = Math.max(0, Math.min(video.height - 1, Math.floor((point.y - top) * video.height / height)));
  return { x, y };
}
