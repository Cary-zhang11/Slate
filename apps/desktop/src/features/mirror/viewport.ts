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
  // 夹取模式：指针拖出画面（含黑边）时把点拉回视频区域内最近位置，
  // 而不是返回 null。用于 move/up —— 否则滑出投影区松手时设备收不到 UP，手势卡死。
  clampOutside = false,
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
  let x = point.x;
  let y = point.y;
  const outside =
    x < viewport.x || x > viewport.x + viewport.width ||
    y < viewport.y || y > viewport.y + viewport.height ||
    x < left || x > left + width ||
    y < top || y > top + height;
  if (outside) {
    if (!clampOutside) return null;
    x = Math.max(left, Math.min(left + width, x));
    y = Math.max(top, Math.min(top + height, y));
  }
  return {
    x: Math.max(0, Math.min(video.width - 1, Math.floor((x - left) * video.width / width))),
    y: Math.max(0, Math.min(video.height - 1, Math.floor((y - top) * video.height / height))),
  };
}
