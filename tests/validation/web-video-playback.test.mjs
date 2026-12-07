import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import test from "node:test";

const source = new URL("../../apps/desktop/src/hooks/useNativeVideo.ts", import.meta.url);
const js = stripTypeScriptTypes(readFileSync(source, "utf8"))
  .replace('import { listen } from "@tauri-apps/api/event";',
    "const listen = (...args) => globalThis.mockVideoListen(...args);")
  .replace('import { invoke } from "@tauri-apps/api/core";',
    "const invoke = (...args) => globalThis.mockVideoInvoke(...args);")
  .replace('"../features/mirror/interaction"',
    JSON.stringify(new URL("../features/mirror/interaction.ts", source).href));
const { attachNativeVideo } = await import(`data:text/javascript;base64,${Buffer.from(js).toString("base64")}`);

const config = Buffer.from([0, 0, 1, 0x67, 0x42, 0, 30, 0, 0, 1, 0x68, 1]).toString("base64");
const frameData = Buffer.from([0, 0, 1, 0x65, 0xff]).toString("base64");

async function fixture(t) {
  const listeners = new Map(), callbacks = new Map(), instances = [], errors = [], diagnostics = [];
  let raf = 0, time = 0;
  let diagnosticTick;
  const context = { drawImage: () => {}, clearRect: t.mock.fn() };
  const canvas = { getContext: () => context, style: {}, width: 640, height: 480 };
  const settings = { configureThrows: false };
  const restore = [];
  let stop;
  t.after(() => {
    try { stop?.(); }
    finally { restore.reverse().forEach((callback) => callback()); }
  });
  const install = (name, value) => {
    const descriptor = Object.getOwnPropertyDescriptor(globalThis, name);
    Object.defineProperty(globalThis, name, { configurable: true, writable: true, value });
    restore.push(() => descriptor
      ? Object.defineProperty(globalThis, name, descriptor)
      : Reflect.deleteProperty(globalThis, name));
  };
  install("performance", { now: () => time });
  install("window", {
    setTimeout, clearTimeout,
    setInterval: (cb) => { diagnosticTick = cb; return 1; },
    clearInterval: () => {},
    requestAnimationFrame: (cb) => { callbacks.set(++raf, cb); return raf; },
    cancelAnimationFrame: (id) => callbacks.delete(id)
  });
  install("mockVideoListen", async (name, cb) => {
    listeners.set(name, cb);
    return () => listeners.delete(name);
  });
  install("VideoDecoder", class {
    state = "unconfigured";
    decodeQueueSize = 0;
    chunks = [];
    constructor(init) { this.init = init; instances.push(this); }
    configure() {
      if (settings.configureThrows) throw Error("configure rejected");
      this.state = "configured";
    }
    decode(chunk) { this.chunks.push(chunk); this.decodeQueueSize++; }
    close() { this.state = "closed"; }
  });
  install("EncodedVideoChunk", class { constructor(init) { Object.assign(this, init); } });
  const onFirstFrame = t.mock.fn();
  const onPlaybackStable = t.mock.fn();
  const onTransportError = t.mock.fn();
  const playback = await attachNativeVideo(canvas, "request", {
    onPlaybackError: (reason) => errors.push(reason),
    onDiagnostics: (sample) => diagnostics.push(sample),
    onFirstFrame, onPlaybackStable, onTransportError
  });
  stop = playback.detach ?? playback;
  return {
    callbacks, context, errors, instances, settings, stop,
    onFirstFrame, onPlaybackStable, onTransportError,
    startBinary: fn => { install("mockVideoInvoke", fn); playback.startBinary(); },
    diagnostics, advance: (ms) => { time += ms; }, tick: () => diagnosticTick(),
    send: (extra = {}, advance = 20) => {
      time += advance;
      listeners.get("native-scrcpy-packet")?.({
        payload: { requestId: "request", pts: time * 1000, key: false, data: frameData, ...extra }
      });
    },
    output: (decoder) => {
      const frame = {
        displayWidth: 1080, displayHeight: 1920, timestamp: decoder.chunks.at(-1)?.timestamp,
        close: t.mock.fn()
      };
      decoder.init.output(frame);
      return frame;
    },
    paint: () => {
      for (const [id, callback] of callbacks) {
        callbacks.delete(id);
        callback();
      }
    }
  };
}

const flush = () => new Promise(resolve => setImmediate(resolve));
function batch(...entries) {
  return Uint8Array.from(Buffer.concat(entries.flatMap(([flags, pts, base64]) => {
    const data = Buffer.from(base64, "base64");
    const header = Buffer.alloc(13);
    header[0] = flags;
    header.writeBigInt64LE(BigInt(pts), 1);
    header.writeUInt32LE(data.length, 9);
    return [header, data];
  }))).buffer;
}

test("raw Web playback pulls serially, ignores legacy events, and drops late responses", async (t) => {
  const f = await fixture(t);
  const reads = [];
  f.startBinary((name, input) => new Promise(resolve => reads.push({ name, input, resolve })));
  assert.equal(reads.length, 1);
  assert.equal(reads[0].name, "device_console_read_web_video");
  assert.deepEqual(reads[0].input, { requestId: "request", readIndex: 0 });
  f.send({ config: true, data: config });
  f.send({ key: true });
  assert.equal(f.instances.length, 0, "legacy event must not mix with binary");
  reads[0].resolve(batch([1, 0, config], [2, 321, frameData]));
  await flush();
  assert.equal(reads.length, 2);
  assert.equal(reads[1].input.readIndex, 1);
  assert.deepEqual(f.instances[0].chunks.map(c => [c.type, c.timestamp]), [["key", 321]]);
  f.tick();
  assert.equal(f.diagnostics[0].base64DecodeMsTotal, 0);
  f.stop();
  reads[1].resolve(batch([0, 1234, frameData]));
  await flush();
  assert.equal(reads.length, 2);
  assert.equal(f.instances[0].chunks.length, 1);
  assert.equal(f.onTransportError.mock.callCount(), 0);
});

test("invalid binary batch fails transport once and never submits a partial GOP", async (t) => {
  const f = await fixture(t);
  const valid = batch([1, 0, config], [2, 321, frameData]);
  const damaged = new Uint8Array(valid.byteLength + 1);
  damaged.set(new Uint8Array(valid));
  f.startBinary(async () => damaged.buffer);
  await flush();
  assert.equal(f.onTransportError.mock.callCount(), 1);
  assert.equal(f.errors.length, 0);
  assert.equal(f.instances.length, 0);
});

test("an active binary stream EOF reconnects without downgrading transport", async (t) => {
  const f = await fixture(t);
  f.startBinary(async () => Uint8Array.of(0).buffer);
  await flush();
  assert.equal(f.errors.length, 1);
  assert.match(f.errors[0], /关闭/);
  assert.equal(f.onTransportError.mock.callCount(), 0);
});

test("overloaded WebCodecs abandons its reference chain and resumes only on an IDR", async (t) => {
  const f = await fixture(t);
  f.send({ config: true, data: config });
  f.send({ key: true });
  for (let i = 0; i < 16; i++) f.send();
  assert.equal(f.instances[0].state, "closed");
  assert.ok(f.instances[0].chunks.length < 17);
  assert.equal(f.instances.length, 1);
  f.send({ key: true });
  assert.equal(f.instances.length, 2);
  assert.deepEqual(f.instances[1].chunks.map((chunk) => chunk.type), ["key"]);
  const stale = f.output(f.instances[0]);
  assert.equal(stale.close.mock.callCount(), 1);
  assert.equal(f.callbacks.size, 0);
});

test("synchronous codec failure reports one fault instead of escaping the event handler", async (t) => {
  const f = await fixture(t);
  f.settings.configureThrows = true;
  f.send({ config: true, data: config });
  for (let i = 0; i < 6; i++) f.send({ key: true });
  assert.equal(f.errors.length, 1);
  assert.match(f.errors[0], /configure rejected/);
  assert.ok(f.instances.every((decoder) => decoder.state === "closed"));
});

test("idle frames do not fail, but sustained input without a presentable frame does", async (t) => {
  const f = await fixture(t);
  f.send({ config: true, data: config });
  f.send({ key: true });
  f.output(f.instances[0]);
  f.paint();
  for (let i = 0; i < 4; i++) f.send({ key: true }, 8000);
  assert.deepEqual(f.errors, []);
  for (let i = 0; i < 16; i++) f.send({ key: true }, 200);
  assert.equal(f.errors.length, 1);
});

test("draw faults and detach always release the latest frame and cancel scheduled work", async (t) => {
  const f = await fixture(t);
  f.send({ config: true, data: config });
  f.send({ key: true });
  f.context.drawImage = () => { throw Error("lost canvas"); };
  const first = f.output(f.instances[0]);
  const latest = f.output(f.instances[0]);
  assert.equal(first.close.mock.callCount(), 1);
  assert.doesNotThrow(f.paint);
  assert.equal(latest.close.mock.callCount(), 1);
  assert.match(f.errors[0], /lost canvas/);
});

test("detach releases a pending frame without drawing it", async (t) => {
  const f = await fixture(t);
  f.send({ config: true, data: config });
  f.send({ key: true });
  const pending = f.output(f.instances[0]);
  f.stop();
  assert.equal(pending.close.mock.callCount(), 1);
  assert.equal(f.callbacks.size, 0);
});

test("Web diagnostics distinguish decode lateness from age at actual canvas draw", async (t) => {
  const f = await fixture(t);
  f.send({ config: true, data: config });
  f.send({ key: true });
  f.advance(12);
  f.output(f.instances[0]);
  f.advance(7);
  f.paint();
  f.tick();
  assert.equal(f.diagnostics[0].webDecodeP95Ms, 12);
  assert.equal(f.diagnostics[0].webPacketToDrawP95Ms, 19);
  f.advance(1000);
  f.tick();
  assert.equal(f.diagnostics[1].webPacketToDrawP95Ms, 0);
});

test("a reused canvas hides old pixels and only becomes ready after a successful new draw", async (t) => {
  const f = await fixture(t);
  assert.deepEqual(f.context.clearRect.mock.calls[0]?.arguments, [0, 0, 640, 480]);
  f.send({ config: true, data: config });
  f.send({ key: true });
  f.output(f.instances[0]);
  assert.equal(f.onFirstFrame.mock.callCount(), 0, "decoder output is not a rendered frame");
  f.paint();
  assert.equal(f.onFirstFrame.mock.callCount(), 1);
  f.send();
  f.output(f.instances[0]);
  f.paint();
  assert.equal(f.onFirstFrame.mock.callCount(), 1);
});

test("a single visible frame cannot replenish retries, even after the grace period", async (t) => {
  const f = await fixture(t);
  f.send({ config: true, data: config });
  f.send({ key: true });
  f.output(f.instances[0]);
  f.paint();
  f.send();
  f.output(f.instances[0]);
  f.paint();
  f.advance(8500);
  f.tick();
  assert.equal(f.onPlaybackStable.mock.callCount(), 0);
  f.send();
  f.output(f.instances[0]);
  assert.equal(f.onPlaybackStable.mock.callCount(), 0, "a new frame must actually be drawn");
  f.paint();
  assert.equal(f.onPlaybackStable.mock.callCount(), 1);
  f.send();
  f.output(f.instances[0]);
  f.paint();
  assert.equal(f.onPlaybackStable.mock.callCount(), 1);
});
