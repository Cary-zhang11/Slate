import { listen } from "@tauri-apps/api/event";
import { acceptsMirrorEvent } from "../features/mirror/interaction";

export interface NativeH264Packet {
  requestId: string;
  config: boolean;
  key: boolean;
  pts: number;
  data: string;
}

export interface NativeVideoSession {
  requestId: string;
  scid: string;
  width: number;
  height: number;
  codec: string;
}

export interface NativeVideoStats {
  requestId: string;
  scid: string;
  width: number;
  height: number;
  packets: number;
  configPackets: number;
  keyFrames: number;
  bytes: number;
  emitted: number;
  queueFull: number;
  /** Rust 侧相邻两包读取完成的间隔 p95（毫秒），反映 socket/编码器出帧抖动 */
  readP95Ms: number;
  /** Rust 侧单包 emit 平均耗时（毫秒），反映 base64+JSON 投递开销 */
  emitAvgMs: number;
  /** 原生呈帧完成间隔、解码器取包滞后、窗口调整等候呈递器锁。 */
  renderFrameIntervalP95Ms: number;
  decoderQueueDelayP95Ms: number;
  uiPresenterLockWaitP95Ms: number;
  /** Rust 侧本窗口每秒读包数，与前端 packetsPerSec 对照可判断 IPC 积压 */
  readPerSec: number;
}

export interface WebCodecsDiagnostics {
  decodedFrames: number;
  decodeErrors: number;
  packetsReceived: number;
  packetsPerSec: number;
  fps: number;
  avgFrameIntervalMs: number;
  p95FrameIntervalMs: number;
  maxFrameIntervalMs: number;
  queuePeak: number;
  base64DecodeMsTotal: number;
  drawMsTotal: number;
  colorRange: string;
  /** Rust 侧读包间隔 p95（毫秒）：socket/编码器出帧抖动 */
  rustReadP95Ms: number;
  /** Rust 侧单包 emit 平均耗时（毫秒）：base64+JSON 投递开销 */
  rustEmitAvgMs: number;
  /** Rust 侧每秒读包数，与 packetsPerSec 对照判断 IPC 是否积压 */
  rustReadPerSec: number;
  timestampMs: number;
}

export interface NativeVideoHandlers {
  onDiagnostics?: (diagnostics: WebCodecsDiagnostics) => void;
}

const KIND_CONFIG = "native-scrcpy-packet";

function base64ToBytes(value: string): Uint8Array {
  const binary = atob(value);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i);
  return bytes;
}

function splitAnnexB(bytes: Uint8Array): Uint8Array[] {
  const units: Uint8Array[] = [];
  let i = 0;
  let start = -1;
  while (i + 2 < bytes.length) {
    const three = bytes[i] === 0 && bytes[i + 1] === 0 && bytes[i + 2] === 1;
    const four =
      !three &&
      i + 3 < bytes.length &&
      bytes[i] === 0 &&
      bytes[i + 1] === 0 &&
      bytes[i + 2] === 0 &&
      bytes[i + 3] === 1;
    if (three || four) {
      if (start >= 0) units.push(bytes.subarray(start, i));
      i += three ? 3 : 4;
      start = i;
      continue;
    }
    i += 1;
  }
  if (start >= 0 && start < bytes.length) units.push(bytes.subarray(start));
  return units;
}

function avcConfigFromAnnexB(bytes: Uint8Array) {
  const units = splitAnnexB(bytes);
  const sps = units.find((unit) => (unit[0] & 0x1f) === 7);
  const pps = units.find((unit) => (unit[0] & 0x1f) === 8);
  if (!sps || !pps || sps.length < 4) return null;

  const description = new Uint8Array(11 + sps.length + pps.length);
  let offset = 0;
  description[offset++] = 1;
  description[offset++] = sps[1];
  description[offset++] = sps[2];
  description[offset++] = sps[3];
  description[offset++] = 0xff;
  description[offset++] = 0xe1;
  description[offset++] = (sps.length >> 8) & 0xff;
  description[offset++] = sps.length & 0xff;
  description.set(sps, offset);
  offset += sps.length;
  description[offset++] = 1;
  description[offset++] = (pps.length >> 8) & 0xff;
  description[offset++] = pps.length & 0xff;
  description.set(pps, offset);

  const hex = (value: number) => value.toString(16).padStart(2, "0");
  return {
    description,
    codec: `avc1.${hex(sps[1])}${hex(sps[2])}${hex(sps[3])}`,
  };
}

function toLengthPrefixed(payload: Uint8Array): Uint8Array {
  const units = splitAnnexB(payload);
  if (units.length === 0) return payload;
  const total = units.reduce((sum, unit) => sum + 4 + unit.length, 0);
  const output = new Uint8Array(total);
  const view = new DataView(output.buffer);
  let offset = 0;
  for (const unit of units) {
    view.setUint32(offset, unit.length);
    offset += 4;
    output.set(unit, offset);
    offset += unit.length;
  }
  return output;
}

export async function attachNativeVideo(
  canvas: HTMLCanvasElement,
  requestId: string,
  handlers: NativeVideoHandlers = {}
): Promise<() => void> {
  const VideoDecoderCtor = (globalThis as unknown as { VideoDecoder?: any }).VideoDecoder;
  const EncodedVideoChunkCtor = (globalThis as unknown as { EncodedVideoChunk?: any })
    .EncodedVideoChunk;
  if (!VideoDecoderCtor || !EncodedVideoChunkCtor) {
    throw new Error("WebCodecs 不可用");
  }

  const context = canvas.getContext("2d", {
    alpha: false,
    desynchronized: true
  } as CanvasRenderingContext2DSettings) as CanvasRenderingContext2D | null;
  if (!context) throw new Error("canvas 2d context 不可用");
  context.imageSmoothingEnabled = true;
  context.imageSmoothingQuality = "high";

  let decoder: any = null;
  // 缓存最近一次 SPS/PPS 配置：scrcpy server 只在流开始发一次 config，
  // 解码器出错关闭后必须靠它在下一个关键帧重建，否则画面永久卡死。
  let lastConfig: { codec: string; description: Uint8Array } | null = null;
  let waitingForKey = true;
  let disposed = false;

  const now = () => (typeof performance !== "undefined" ? performance.now() : Date.now());
  let decodedFrames = 0;
  let decodeErrors = 0;
  let packetsReceived = 0;
  let packetsSinceTick = 0;
  let queuePeak = 0;
  let base64DecodeMsTotal = 0;
  let drawMsTotal = 0;
  let colorRange = "unknown";
  // Rust 侧最近一次 2 秒窗口的诊断值，由 native-video-stats 事件更新。
  const rustStats = { readP95Ms: 0, emitAvgMs: 0, readPerSec: 0 };
  let lastFrameAt = 0;
  let framesSinceTick = 0;
  const intervals: number[] = [];

  // 只画最新帧：解码回调只登记帧（过期帧立即 close），rAF 按显示周期取最新
  // 帧绘制。解码器照常解每一帧（H.264 参考链不断），但渲染永不积压——
  // 机器偶发卡顿时延迟以 1 个显示周期为上界，不会越拖越后。
  let pendingFrame: any = null;
  let rafPending = false;

  const drawLatest = () => {
    rafPending = false;
    const frame = pendingFrame;
    pendingFrame = null;
    if (!frame) return;
    if (disposed) {
      frame.close?.();
      return;
    }
    // scrcpy server 编码的是 limited range（SPS video_full_range_flag=0，
    // Y∈[16,235]，BT.709）。scrcpy 桌面客户端在渲染 shader 里做 limited→full
    // 拉伸；WebCodecs 解码后 drawImage 到 canvas 2d 时 Chromium 不做这一步，
    // 于是黑变 6% 灰、白变 92% 灰，整幅画面像蒙了一层灰。
    // 按 VideoFrame 的色彩范围自适应校正：out = (in-16/255)/(219/255)
    //   ≈ contrast(1.164)（截距差 <1%，肉眼不可见），只作用于本 canvas。
    if (colorRange === "unknown") {
      const cs = frame.colorSpace as { fullRange?: boolean } | undefined;
      if (cs?.fullRange === false) {
        colorRange = "limited→full";
        canvas.style.filter = "contrast(1.164)";
      } else if (cs?.fullRange === true) {
        colorRange = "full";
      }
      // scrcpy 固定输出 limited；若解码器没填充 colorSpace，30 帧后按 limited 处理。
      if (colorRange === "unknown" && decodedFrames >= 29) {
        colorRange = "limited→full(assumed)";
        canvas.style.filter = "contrast(1.164)";
      }
    }
    // backing 保持视频原生分辨率，drawImage 1:1 不失真；缩放交给 CSS
    // 合成器（GPU 双线性）一次完成。这是 Cove 的做法（screen.js:959-971）。
    // 之前把 backing 降到 CSS 尺寸（如 1080→375）等于在 JS 侧先做一次
    // imageSmoothingQuality=high 的有损下采样，细节被抹掉，画面发糊。
    const targetWidth = frame.displayWidth as number;
    const targetHeight = frame.displayHeight as number;
    if (canvas.width !== targetWidth || canvas.height !== targetHeight) {
      canvas.width = targetWidth;
      canvas.height = targetHeight;
      // 改 backing 会重置 context 状态，需重新设置采样质量。
      context.imageSmoothingEnabled = true;
      context.imageSmoothingQuality = "high";
    }
    const drawStart = now();
    context.drawImage(frame, 0, 0, targetWidth, targetHeight);
    drawMsTotal += now() - drawStart;
    frame.close?.();
  };

  const onDecoded = (frame: any) => {
    if (disposed) {
      frame.close?.();
      return;
    }
    decodedFrames += 1;
    framesSinceTick += 1;
    const arrivedAt = now();
    if (lastFrameAt > 0) {
      intervals.push(arrivedAt - lastFrameAt);
      if (intervals.length > 240) intervals.shift();
    }
    lastFrameAt = arrivedAt;
    if (pendingFrame) pendingFrame.close?.();
    pendingFrame = frame;
    if (!rafPending) {
      rafPending = true;
      window.requestAnimationFrame(drawLatest);
    }
  };

  const emitDiagnostics = (elapsedMs: number) => {
    if (!handlers.onDiagnostics || elapsedMs <= 0) return;
    // 只统计"连续出帧"的间隔：静止时 scrcpy 编码器不出帧（间隔可达数百毫秒），
    // 那些空档混进来会把 p95 抬到 100ms 以上，与实测 60fps 自相矛盾。
    // 用 STALL_MS 把静止空档排除，p95 才代表真实的出帧抖动。
    const STALL_MS = 200;
    const active = intervals.filter((value) => value <= STALL_MS);
    const sorted = [...active].sort((a, b) => a - b);
    const pick = (ratio: number) =>
      sorted.length ? sorted[Math.min(sorted.length - 1, Math.floor(sorted.length * ratio))] : 0;
    const avg = sorted.length
      ? sorted.reduce((sum, value) => sum + value, 0) / sorted.length
      : 0;
    handlers.onDiagnostics({
      decodedFrames,
      decodeErrors,
      packetsReceived,
      packetsPerSec: (packetsSinceTick * 1000) / elapsedMs,
      fps: (framesSinceTick * 1000) / elapsedMs,
      avgFrameIntervalMs: avg,
      p95FrameIntervalMs: pick(0.95),
      maxFrameIntervalMs: sorted.length ? sorted[sorted.length - 1] : 0,
      queuePeak,
      base64DecodeMsTotal,
      drawMsTotal,
      colorRange,
      rustReadP95Ms: rustStats.readP95Ms,
      rustEmitAvgMs: rustStats.emitAvgMs,
      rustReadPerSec: rustStats.readPerSec,
      timestampMs: now()
    });
    intervals.length = 0;
    packetsSinceTick = 0;
    framesSinceTick = 0;
  };

  const stopDecoder = () => {
    try {
      if (decoder && decoder.state !== "closed") decoder.close();
    } catch {
      // ignore decoder close failure
    }
    decoder = null;
    waitingForKey = true;
  };

  const createDecoder = (avc: { codec: string; description: Uint8Array }) => {
    stopDecoder();
    let instance: any = null;
    instance = new VideoDecoderCtor({
      output: onDecoded,
      error: (error: unknown) => {
        decodeErrors += 1;
        console.error("WebCodecs decode error", error);
        // 出错后 decoder 已转入 closed，继续喂帧无效：置空等待关键帧自动重建，
        // 避免画面永久冻结在最后一帧。
        if (decoder === instance) {
          decoder = null;
          waitingForKey = true;
        }
      }
    });
    instance.configure({
      codec: avc.codec,
      description: avc.description,
      optimizeForLatency: true
    });
    decoder = instance;
  };

  const configureDecoder = (payload: Uint8Array) => {
    const avc = avcConfigFromAnnexB(payload);
    if (!avc) return;
    lastConfig = avc;
    createDecoder(avc);
  };

  const handleFrame = (payload: Uint8Array, isKey: boolean, pts: number) => {
    // 解码器崩溃关闭后：用缓存 config 在关键帧处自动重建，无需手动重连。
    if (!decoder && isKey && lastConfig) createDecoder(lastConfig);
    if (!decoder || decoder.state !== "configured") return;
    if (waitingForKey) {
      if (!isKey) return;
      waitingForKey = false;
    }
    const chunk = new EncodedVideoChunkCtor({
      type: isKey ? "key" : "delta",
      timestamp: pts,
      data: toLengthPrefixed(payload)
    });
    decoder.decode(chunk);
    if (typeof decoder.decodeQueueSize === "number") {
      queuePeak = Math.max(queuePeak, decoder.decodeQueueSize);
    }
  };

  const unlistenPacket = await listen<NativeH264Packet>(KIND_CONFIG, ({ payload }) => {
    if (disposed || !acceptsMirrorEvent(requestId, payload)) return;
    const decodeStart = now();
    const bytes = base64ToBytes(payload.data);
    base64DecodeMsTotal += now() - decodeStart;
    packetsReceived += 1;
    packetsSinceTick += 1;
    if (payload.config) configureDecoder(bytes);
    else handleFrame(bytes, payload.key, payload.pts);
  });
  let unlistenStats: () => void;
  try {
    unlistenStats = await listen<NativeVideoStats>("native-video-stats", ({ payload }) => {
      if (disposed || !acceptsMirrorEvent(requestId, payload)) return;
      rustStats.readP95Ms = payload.readP95Ms;
      rustStats.emitAvgMs = payload.emitAvgMs;
      rustStats.readPerSec = payload.readPerSec;
    });
  } catch (error) {
    disposed = true;
    unlistenPacket();
    stopDecoder();
    throw error;
  }

  let lastTick = now();
  const diagTimer = window.setInterval(() => {
    const tick = now();
    emitDiagnostics(tick - lastTick);
    lastTick = tick;
  }, 1000);

  return () => {
    disposed = true;
    window.clearInterval(diagTimer);
    if (pendingFrame) {
      pendingFrame.close?.();
      pendingFrame = null;
    }
    unlistenPacket();
    unlistenStats();
    stopDecoder();
    canvas.style.filter = "";
  };
}
