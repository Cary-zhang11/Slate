import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";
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
  hostQueueResyncs: number;
  hostVideoQueueP95Ms: number;
  nativeDecodeWorkP95Ms: number;
  nativePresentWorkP95Ms: number;
  decoderPath?: "cpu-nv12" | "gpu-d3d11";
  controlQueueP95Ms: number;
  controlJobP95Ms: number;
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
  queueResets: number;
  base64DecodeMsTotal: number;
  drawMsTotal: number;
  webDecodeP95Ms: number;
  webPacketToDrawP95Ms: number;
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
  onPlaybackError?: (reason: string) => void;
  onFirstFrame?: () => void;
  onPlaybackStable?: () => void;
  onTransportError?: (reason: string) => void;
}

type VideoPacket = Omit<NativeH264Packet, "requestId" | "data"> & { data: string | Uint8Array };

function binaryPackets(body: ArrayBuffer): VideoPacket[] {
  const header = 13;
  const maxPayload = 16 * 1024 * 1024;
  const view = new DataView(body);
  if (body.byteLength > maxPayload + header) throw new Error("oversized Web video batch");
  const packets: VideoPacket[] = [];
  for (let offset = 0; offset < body.byteLength; ) {
    if (packets.length === 4 || body.byteLength - offset < header) {
      throw new Error("invalid Web video batch header");
    }
    const flags = view.getUint8(offset);
    const pts = Number(view.getBigInt64(offset + 1, true));
    const length = view.getUint32(offset + 9, true);
    offset += header;
    if (flags > 3 || !Number.isSafeInteger(pts) || !length || length > body.byteLength - offset) {
      throw new Error("invalid Web video batch payload");
    }
    packets.push({ config: !!(flags & 1), key: !!(flags & 2), pts, data: new Uint8Array(body, offset, length) });
    offset += length;
  }
  return packets;
}

const PACKET_EVENT = "native-scrcpy-packet";
const MAX_DECODE_QUEUE = 12;
// Keep this grace interval in sync with the native presenter.
const PLAYBACK_STABLE_AFTER_MS = 8000;
const MAX_CONSECUTIVE_ERRORS = 3;
const PACKET_IDLE_GAP_MS = 1000;
const ACTIVE_STALL_MS = 2500;
const ACTIVE_STALL_MIN_PACKETS = 8;
const MAX_TIMING_SAMPLES = 240;
const MAX_TIMED_PACKETS = 64;

function sampleTiming(samples: number[], value: number) {
  if (samples.length === MAX_TIMING_SAMPLES) samples.shift();
  samples.push(value);
}

function timingP95(samples: number[]) {
  samples.sort((a, b) => a - b);
  return samples[Math.min(samples.length - 1, Math.floor(samples.length * 0.95))] ?? 0;
}

function base64ToBytes(value: string): Uint8Array {
  const fromBase64 = (Uint8Array as typeof Uint8Array & {
    fromBase64?: (value: string) => Uint8Array;
  }).fromBase64;
  if (fromBase64) return fromBase64(value);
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
): Promise<{ detach: () => void; startBinary: () => void }> {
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
  // The canvas stays mounted across requests. Never pair the previous device
  // or orientation's pixels with newly connected control geometry.
  context.clearRect(0, 0, canvas.width, canvas.height);
  context.imageSmoothingEnabled = true;
  context.imageSmoothingQuality = "high";

  let decoder: any = null;
  // 缓存最近一次 SPS/PPS 配置：scrcpy server 只在流开始发一次 config，
  // 解码器出错关闭后必须靠它在下一个关键帧重建，否则画面永久卡死。
  let lastConfig: { codec: string; description: Uint8Array } | null = null;
  let disposed = false;
  let failed = false;
  let firstDrawAt: number | null = null;
  let stableReported = false;
  let consecutiveErrors = 0;
  let lastPacketAt: number | null = null;
  let activeSince: number | null = null;
  let activePackets = 0;

  const now = () => (typeof performance !== "undefined" ? performance.now() : Date.now());
  let decodedFrames = 0;
  let decodeErrors = 0;
  let packetsReceived = 0;
  let packetsSinceTick = 0;
  let queuePeak = 0;
  let queueResets = 0;
  let base64DecodeMsTotal = 0;
  let drawMsTotal = 0;
  let colorRange = "unknown";
  // Rust 侧最近一次 2 秒窗口的诊断值，由 native-video-stats 事件更新。
  const rustStats = { readP95Ms: 0, emitAvgMs: 0, readPerSec: 0 };
  let lastFrameAt = 0;
  let framesSinceTick = 0;
  const intervals: number[] = [];
  const decodeTimes: number[] = [];
  const packetToDrawTimes: number[] = [];
  const packetTimings = new Map<number, { receivedAt: number; submittedAt: number }>();

  // 只画最新帧：解码回调只登记帧（过期帧立即 close），rAF 按显示周期取最新
  // 帧绘制。正常情况下解码器仍处理完整的 H.264 参考链，但画布不排队。
  let pendingFrame: any = null;
  let pendingReceivedAt: number | null = null;
  let drawRaf: number | null = null;

  const renderFrame = (frame: any) => {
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
  };

  const drawLatest = () => {
    drawRaf = null;
    const frame = pendingFrame;
    const receivedAt = pendingReceivedAt;
    pendingFrame = null;
    pendingReceivedAt = null;
    if (!frame) return;
    try {
      if (disposed || failed) return;
      renderFrame(frame);
      const drawnAt = now();
      if (receivedAt !== null) sampleTiming(packetToDrawTimes, drawnAt - receivedAt);
      if (firstDrawAt === null) {
        firstDrawAt = drawnAt;
        handlers.onFirstFrame?.();
      } else if (!stableReported && drawnAt - firstDrawAt >= PLAYBACK_STABLE_AFTER_MS) {
        stableReported = true;
        handlers.onPlaybackStable?.();
      }
      consecutiveErrors = 0;
      activeSince = null;
      activePackets = 0;
    } catch (error) {
      failPlayback("WebCodecs 画面呈现失败", error);
    } finally {
      frame.close?.();
    }
  };

  const onDecoded = (frame: any) => {
    if (disposed || failed) {
      frame.close?.();
      return;
    }
    decodedFrames += 1;
    framesSinceTick += 1;
    const arrivedAt = now();
    const timing = packetTimings.get(frame.timestamp);
    if (timing) {
      sampleTiming(decodeTimes, arrivedAt - timing.submittedAt);
      packetTimings.delete(frame.timestamp);
    }
    if (lastFrameAt > 0) {
      intervals.push(arrivedAt - lastFrameAt);
      if (intervals.length > 240) intervals.shift();
    }
    lastFrameAt = arrivedAt;
    if (pendingFrame) pendingFrame.close?.();
    pendingFrame = frame;
    pendingReceivedAt = timing?.receivedAt ?? null;
    if (drawRaf === null) {
      drawRaf = window.requestAnimationFrame(drawLatest);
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
      queueResets,
      base64DecodeMsTotal,
      drawMsTotal,
      webDecodeP95Ms: timingP95(decodeTimes),
      webPacketToDrawP95Ms: timingP95(packetToDrawTimes),
      colorRange,
      rustReadP95Ms: rustStats.readP95Ms,
      rustEmitAvgMs: rustStats.emitAvgMs,
      rustReadPerSec: rustStats.readPerSec,
      timestampMs: now()
    });
    intervals.length = 0;
    decodeTimes.length = 0;
    packetToDrawTimes.length = 0;
    packetsSinceTick = 0;
    framesSinceTick = 0;
  };

  const stopDecoder = () => {
    const previous = decoder;
    decoder = null;
    try {
      if (previous && previous.state !== "closed") previous.close();
    } catch {
      // ignore decoder close failure
    }
    if (drawRaf !== null) {
      window.cancelAnimationFrame(drawRaf);
      drawRaf = null;
    }
    pendingFrame?.close?.();
    pendingFrame = null;
    pendingReceivedAt = null;
    packetTimings.clear();
  };

  const failPlayback = (message: string, error?: unknown) => {
    if (failed || disposed) return;
    failed = true;
    stopDecoder();
    const detail = error instanceof Error ? error.message : "";
    handlers.onPlaybackError?.(detail ? `${message}：${detail}` : message);
  };

  const onDecodeError = (error: unknown) => {
    decodeErrors += 1;
    consecutiveErrors += 1;
    stopDecoder();
    if (consecutiveErrors >= MAX_CONSECUTIVE_ERRORS) {
      failPlayback("WebCodecs 持续解码失败", error);
    }
  };

  const trackActiveInput = (receivedAt: number) => {
    const idle = lastPacketAt === null || receivedAt - lastPacketAt >= PACKET_IDLE_GAP_MS;
    lastPacketAt = receivedAt;
    // 后台 rAF 可能暂停；静止的手机也不一定持续编码。两者都不应触发重连。
    if (globalThis.document?.hidden) {
      activeSince = null;
      activePackets = 0;
      return;
    }
    if (idle || activeSince === null) {
      activeSince = receivedAt;
      activePackets = 0;
    }
    activePackets += 1;
    if (activePackets >= ACTIVE_STALL_MIN_PACKETS && receivedAt - activeSince >= ACTIVE_STALL_MS) {
      failPlayback("WebCodecs 持续收到视频包，但未能呈现画面");
    }
  };

  const createDecoder = (avc: { codec: string; description: Uint8Array }) => {
    const instance = new VideoDecoderCtor({
      output: (frame: any) => {
        if (decoder === instance) onDecoded(frame);
        else frame.close?.();
      },
      error: (error: unknown) => {
        if (decoder === instance) onDecodeError(error);
      }
    });
    // configure() 同步抛出时也能由 stopDecoder 关闭此实例。
    decoder = instance;
    instance.configure({
      codec: avc.codec,
      description: avc.description,
      optimizeForLatency: true
    });
  };

  const decodeBytes = (data: string | Uint8Array) => {
    if (typeof data !== "string") return data;
    const start = now();
    const bytes = base64ToBytes(data);
    base64DecodeMsTotal += now() - start;
    return bytes;
  };
  const handleFrame = (packet: VideoPacket, receivedAt: number) => {
    // 不单独丢弃 delta（它可能是后续帧的参考）。积压时放弃整个旧参考链，
    // 只在收到关键帧时用缓存的 SPS/PPS 重建；等待期间无需做 base64/AVCC 转换。
    if (decoder && decoder.decodeQueueSize >= MAX_DECODE_QUEUE) {
      queueResets += 1;
      stopDecoder();
    }
    if (!decoder) {
      if (!packet.key || !lastConfig) return;
      createDecoder(lastConfig);
    }
    const chunk = new EncodedVideoChunkCtor({
      type: packet.key ? "key" : "delta",
      timestamp: packet.pts,
      data: toLengthPrefixed(decodeBytes(packet.data))
    });
    if (handlers.onDiagnostics) {
      if (packetTimings.size === MAX_TIMED_PACKETS) {
        const oldest = packetTimings.keys().next();
        if (!oldest.done) packetTimings.delete(oldest.value);
      }
      packetTimings.set(packet.pts, { receivedAt, submittedAt: now() });
    }
    decoder.decode(chunk);
    if (typeof decoder.decodeQueueSize === "number") {
      queuePeak = Math.max(queuePeak, decoder.decodeQueueSize);
    }
  };

  const handlePacket = (payload: VideoPacket) => {
    if (disposed || failed) return;
    packetsReceived += 1;
    packetsSinceTick += 1;
    try {
      if (payload.config) {
        stopDecoder();
        lastConfig = null;
        lastConfig = avcConfigFromAnnexB(decodeBytes(payload.data));
        if (!lastConfig) throw new Error("无效的 AVC SPS/PPS");
        // 新流配置也可能更换色彩范围，例如旋转后编码器重建。
        colorRange = "unknown";
        canvas.style.filter = "";
      } else {
        const receivedAt = now();
        trackActiveInput(receivedAt);
        if (!failed) handleFrame(payload, receivedAt);
      }
    } catch (error) {
      onDecodeError(error);
    }
  };
  let useBinary = false;
  let cancelRead: (() => void) | undefined;
  const pullBinary = async () => {
    try {
      let readIndex = 0;
      while (!disposed && !failed) {
        const body = await new Promise<ArrayBuffer>((resolve, reject) => {
          const timer = window.setTimeout(() => reject(new Error("Web video IPC read timed out")), 5000);
          cancelRead = () => {
            window.clearTimeout(timer);
            reject(new Error("Web video stopped"));
          };
          invoke<ArrayBuffer>("device_console_read_web_video", { requestId, readIndex })
            .then(resolve, reject).finally(() => window.clearTimeout(timer));
        });
        cancelRead = undefined;
        if (disposed || failed) return;
        if (!(body instanceof ArrayBuffer)) throw new Error("Web video IPC did not return binary data");
        if (body.byteLength === 1 && new Uint8Array(body)[0] === 0) {
          failPlayback("Web 视频流已关闭");
          return;
        }
        // Validate the whole batch before submitting any of it to WebCodecs.
        for (const packet of binaryPackets(body)) handlePacket(packet);
        readIndex += 1;
        // One outstanding read. Do not ask the host for another batch until
        // this one has been processed by the frontend.
      }
    } catch (error) {
      cancelRead = undefined;
      if (!disposed && !failed) {
        const message = `Web 二进制投屏传输失败 · ${String(error)}`;
        if (handlers.onTransportError) handlers.onTransportError(message);
        else failPlayback(message);
      }
    }
  };
  const unlistenPacket = await listen<NativeH264Packet>(PACKET_EVENT, ({ payload }) => {
    if (!useBinary && acceptsMirrorEvent(requestId, payload)) handlePacket(payload);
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
    if (failed) return;
    const tick = now();
    emitDiagnostics(tick - lastTick);
    lastTick = tick;
  }, 1000);

  return {
    startBinary: () => {
      if (useBinary || disposed || failed) return;
      useBinary = true;
      void pullBinary();
    },
    detach: () => {
      if (disposed) return;
      disposed = true;
      cancelRead?.();
      window.clearInterval(diagTimer);
      stopDecoder();
      unlistenPacket();
      unlistenStats();
      canvas.style.filter = "";
    }
  };
}
