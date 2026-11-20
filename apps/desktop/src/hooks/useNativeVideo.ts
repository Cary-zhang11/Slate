import { listen } from "@tauri-apps/api/event";

export interface NativeH264Packet {
  config: boolean;
  key: boolean;
  pts: number;
  data: string;
}

export interface NativeVideoSession {
  scid: string;
  width: number;
  height: number;
  codec: string;
}

export interface NativeVideoStats {
  scid: string;
  width: number;
  height: number;
  packets: number;
  configPackets: number;
  keyFrames: number;
  bytes: number;
  emitted: number;
  dropped: number;
}

export interface NativeVideoHandlers {
  onSession?: (session: NativeVideoSession) => void;
  onStats?: (stats: NativeVideoStats) => void;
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

  let decoder: any = null;
  let decodedSurface: any = null;
  let waitingForKey = true;
  let disposed = false;

  const onDecoded = (frame: any) => {
    if (disposed) {
      frame.close?.();
      return;
    }
    if (canvas.width !== frame.displayWidth || canvas.height !== frame.displayHeight) {
      canvas.width = frame.displayWidth;
      canvas.height = frame.displayHeight;
      decodedSurface = null;
    }
    if (!decodedSurface) {
      const OffscreenCanvasCtor = (globalThis as unknown as { OffscreenCanvas?: any })
        .OffscreenCanvas;
      decodedSurface = OffscreenCanvasCtor
        ? new OffscreenCanvasCtor(canvas.width, canvas.height)
        : null;
    }
    if (decodedSurface) {
      decodedSurface.getContext("2d").drawImage(frame, 0, 0);
      context.drawImage(decodedSurface, 0, 0, canvas.width, canvas.height);
    } else {
      context.drawImage(frame, 0, 0, canvas.width, canvas.height);
    }
    frame.close?.();
  };

  const stopDecoder = () => {
    try {
      if (decoder && decoder.state !== "closed") decoder.close();
    } catch {
      // ignore decoder close failure
    }
    decoder = null;
    decodedSurface = null;
    waitingForKey = true;
  };

  const configureDecoder = (payload: Uint8Array) => {
    const avc = avcConfigFromAnnexB(payload);
    if (!avc) return;
    stopDecoder();
    decoder = new VideoDecoderCtor({
      output: onDecoded,
      error: (error: unknown) => console.error("WebCodecs decode error", error)
    });
    decoder.configure({
      codec: avc.codec,
      description: avc.description,
      optimizeForLatency: true
    });
  };

  const handleFrame = (payload: Uint8Array, isKey: boolean, pts: number) => {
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
  };

  const unlistenPacket = await listen<NativeH264Packet>(KIND_CONFIG, ({ payload }) => {
    if (disposed) return;
    const bytes = base64ToBytes(payload.data);
    if (payload.config) configureDecoder(bytes);
    else handleFrame(bytes, payload.key, payload.pts);
  });
  const unlistenSession = await listen<NativeVideoSession>("native-video-opened", ({ payload }) => {
    if (!disposed) handlers.onSession?.(payload);
  });
  const unlistenStats = await listen<NativeVideoStats>("native-video-stats", ({ payload }) => {
    if (!disposed) handlers.onStats?.(payload);
  });

  return () => {
    disposed = true;
    unlistenPacket();
    unlistenSession();
    unlistenStats();
    stopDecoder();
  };
}
