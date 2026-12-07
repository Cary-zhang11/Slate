import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import test from "node:test";
import * as interaction from "../../apps/desktop/src/features/mirror/interaction.ts";
import * as viewport from "../../apps/desktop/src/features/mirror/viewport.ts";

// Use the existing desktop compiler. Run the real component and its JSX handlers
// with only the React/DOM host and Tauri boundary substituted; no app or device.
const desktop = new URL("../../apps/desktop/", import.meta.url);
const ts = createRequire(new URL("package.json", desktop))("typescript");
const source = readFileSync(new URL("src/features/mirror/MirrorPanel.tsx", desktop), "utf8");
const { outputText } = ts.transpileModule(source, {
  fileName: "MirrorPanel.tsx",
  compilerOptions: {
    target: ts.ScriptTarget.ES2022,
    module: ts.ModuleKind.CommonJS,
    jsx: ts.JsxEmit.ReactJSX
  }
});
const load = new Function("require", "exports", "window", "document", outputText);

const findNode = (node, matches) => {
  if (Array.isArray(node)) return node.map(child => findNode(child, matches)).find(Boolean);
  if (!node?.props) return;
  return matches(node) ? node : findNode(node.props.children, matches);
};

async function mountMirror(showFirstFrame = true, supportsBinary = false) {
  let selectedSerial = "a";
  let cursor = 0;
  let dirty = true;
  const slots = [];
  const layoutEffects = [];
  const effects = [];
  const useEffectIn = queue => (fn, deps) => {
    const index = cursor++;
    const previous = slots[index];
    if (deps && previous?.deps && deps.every((value, i) => Object.is(value, previous.deps[i]))) return;
    queue.push(() => {
      previous?.cleanup?.();
      slots[index] = { deps, cleanup: fn() };
    });
  };
  const react = {
    useRef: current => slots[cursor++] ??= { current },
    useState: initial => {
      const index = cursor++;
      if (!slots[index]) slots[index] = { value: initial };
      return [slots[index].value, update => {
        const previous = slots[index].value;
        const value = typeof update === "function" ? update(previous) : update;
        if (!Object.is(previous, value)) dirty = true;
        slots[index].value = value;
      }];
    },
    useEffect: useEffectIn(effects),
    useLayoutEffect: useEffectIn(layoutEffects)
  };
  const scheduledDelays = [];
  const timers = new Map();
  const window = Object.assign(new EventTarget(), {
    localStorage: { getItem: () => null },
    setTimeout: (callback, delay) => {
      const id = scheduledDelays.push(delay);
      timers.set(id, { delay, callback });
      return id;
    },
    clearTimeout: id => { timers.delete(id); }
  });
  const document = Object.assign(new EventTarget(), {
    hidden: false,
    activeElement: null,
    body: { classList: { remove() {} } }
  });
  const stage = {
    focus() { document.activeElement = stage; },
    blur() { document.activeElement = null; },
    contains: target => target === stage || target === canvas
  };
  const captured = new Set();
  let rect = { left: 0, top: 0, width: 200, height: 200 };
  const canvas = {
    getBoundingClientRect: () => rect,
    hasPointerCapture: id => captured.has(id),
    setPointerCapture: id => captured.add(id),
    releasePointerCapture: id => {
      captured.delete(id);
      pointer("onLostPointerCapture", { pointerId: id });
    }
  };
  const calls = [];
  const starts = [];
  const subscriptions = new Map();
  const videoHandlers = new Map();
  let touchReply = () => Promise.resolve({ ok: true });
  const media = {
    setRendererMode: async () => {},
    destroyNativeSurface: async () => {},
    startNativeScrcpy: async (serial, _server, requestId, binaryVideo) => {
      starts.push({ serial, requestId, binaryVideo });
      return { scid: "test", port: 0, webBinary: supportsBinary && binaryVideo };
    },
    stopNativeScrcpy: async () => true,
    nativeTouch: (...args) => {
      calls.push(["touch", ...args]);
      return touchReply(...args);
    },
    nativeScroll: async (...args) => { calls.push(["scroll", ...args]); },
    nativeTapKey: async (...args) => { calls.push(["key", ...args]); return true; },
    nativeReleaseInputs: async (...args) => { calls.push(["release", ...args]); }
  };
  const jsx = (type, props) => ({ type, props });
  const modules = {
    react,
    "react/jsx-runtime": { jsx, jsxs: jsx },
    "@tauri-apps/api/event": {
      listen: async (name, fn) => {
        subscriptions.set(name, fn);
        return () => subscriptions.delete(name);
      }
    },
    "./interaction": interaction,
    "./viewport": viewport,
    "../../hooks/useMedia": media,
    "../../hooks/useDevices": {
      listDevices: async () => ["a", "b"].map(serial => ({ serial, usable: true })),
      readDeviceInfo: async () => null
    },
    "../devices/transport": { deviceTransport: () => "test" },
    "../../components/Icon": {},
    "../../hooks/useScreenshot": {},
    "../../hooks/useRecording": {},
    "../../hooks/useNativeVideo": {
      attachNativeVideo: async (_canvas, requestId, handlers) => {
        videoHandlers.set(requestId, handlers);
        return { detach() {}, startBinary() {} };
      }
    }
  };
  const component = {};
  load(id => {
    assert.ok(id in modules, `unexpected MirrorPanel import: ${id}`);
    return modules[id];
  }, component, window, document);

  let canvasProps;
  let stageProps;
  const dispatches = [];
  const dispatch = action => dispatches.push(action);
  const render = (runPassiveEffects = true) => {
    cursor = 0;
    dirty = false;
    const tree = component.MirrorPanel({
      state: { selectedSerial, zoom: 1, viewMode: "compact", events: [] },
      dispatch,
      videoOnly: true
    });
    canvasProps = findNode(tree, node => node.type === "canvas").props;
    stageProps = findNode(tree, node => node.props.className === "dc-screen").props;
    canvasProps.ref.current = canvas;
    stageProps.ref.current = stage;
    layoutEffects.splice(0).forEach(fn => fn());
    if (runPassiveEffects) effects.splice(0).forEach(fn => fn());
  };
  const flush = async () => {
    effects.splice(0).forEach(fn => fn());
    for (let i = 0; i < 20; i++) {
      await new Promise(resolve => setImmediate(resolve));
      if (!dirty) return;
      render();
    }
    assert.fail("MirrorPanel did not settle");
  };
  const present = requestId => videoHandlers.get(requestId)?.onFirstFrame?.();
  const transportFailure = requestId => videoHandlers.get(requestId)?.onTransportError?.("synthetic raw IPC error");
  const runTimer = delay => {
    const [id, { callback }] = [...timers].find(([, entry]) => entry.delay === delay);
    timers.delete(id);
    callback();
  };
  const open = (showFrame = true) => {
    const { requestId } = starts.at(-1);
    subscriptions.get("native-video-opened")({
      payload: { requestId, scid: "test", width: 100, height: 200, codec: "h264" }
    });
    if (showFrame) present(requestId);
    render();
    return requestId;
  };
  const pointer = (type, overrides = {}) => {
    canvasProps[type]({
      currentTarget: canvas,
      pointerId: 7,
      pointerType: "mouse",
      button: 0,
      buttons: 1,
      pressure: 0.5,
      clientX: 80,
      clientY: 50,
      preventDefault() {},
      ...overrides
    });
  };
  const wheel = () => pointer("onWheel", { deltaX: -50, deltaY: 100, deltaMode: 0 });
  render();
  await flush();
  assert.equal(starts.at(-1).serial, "a");
  const requestId = open(showFirstFrame);
  calls.length = 0;
  dispatches.length = 0;
  return {
    pointer, wheel, window, document, calls, requestId, flush, open, present, starts, captured, dispatches,
    scheduledDelays, transportFailure, runTimer,
    setReply: fn => { touchReply = fn; },
    setRect: value => { rect = value; },
    select: serial => { selectedSerial = serial; render(false); },
    stageBlur: relatedTarget => stageProps.onBlur({ currentTarget: stage, relatedTarget })
  };
}

const action = (mirror, kind, x = 30, y = 50, requestId = mirror.requestId) =>
  ["touch", requestId, kind, x, y, 0];

test("pointerup that releases capture submits exactly one UP", async () => {
  const m = await mountMirror();
  m.pointer("onPointerDown");
  m.pointer("onPointerUp", { clientX: 300 });
  assert.deepEqual(m.calls, [action(m, "down"), action(m, "up", 99)]);
  assert.equal(m.captured.size, 0);
});

test("letterbox, stray events and a second pointer cannot own a gesture", async () => {
  const m = await mountMirror();
  m.pointer("onPointerDown", { clientX: 20 });
  m.pointer("onPointerMove", { clientX: 90 });
  m.pointer("onPointerUp");
  assert.deepEqual(m.calls, []);
  assert.equal(m.captured.size, 0);

  m.pointer("onPointerDown");
  m.pointer("onPointerDown", { pointerId: 8, pointerType: "touch" });
  m.pointer("onPointerMove", { pointerId: 8, clientX: 100 });
  m.pointer("onLostPointerCapture", { pointerId: 8 });
  m.pointer("onPointerUp", { pointerId: 8 });
  m.pointer("onPointerUp");
  assert.deepEqual(m.calls, [action(m, "down"), action(m, "up")]);
});

test("capture refusal does not start a contact or strand later input", async () => {
  const m = await mountMirror();
  m.pointer("onPointerDown", { currentTarget: {
    getBoundingClientRect: () => ({ left: 0, top: 0, width: 200, height: 200 }),
    setPointerCapture() {},
    hasPointerCapture: () => false
  } });
  m.pointer("onPointerMove", { clientX: 100 });
  m.pointer("onPointerUp");
  assert.deepEqual(m.calls, []);
  m.pointer("onPointerDown");
  m.pointer("onPointerUp");
  assert.deepEqual(m.calls, [action(m, "down"), action(m, "up")]);
});

test("when native rejects a DOWN, later pointer events do not continue it", async () => {
  const m = await mountMirror();
  m.setReply(() => Promise.resolve({ ok: false, error: "touch not sent" }));
  m.pointer("onPointerDown");
  await m.flush();
  m.pointer("onPointerMove", { clientX: 100 });
  m.pointer("onPointerUp");
  assert.deepEqual(m.calls, [action(m, "down")]);
  assert.equal(m.captured.size, 0);
});

test("releasing the primary mouse button while another is held ends the contact", async () => {
  const m = await mountMirror();
  m.pointer("onPointerDown");
  m.pointer("onPointerMove", { clientX: 90, buttons: 3, button: 2 });
  m.pointer("onPointerMove", { clientX: 95, buttons: 2, button: 0 });
  m.pointer("onPointerMove", { clientX: 100, buttons: 2, button: -1 });
  m.pointer("onPointerUp", { clientX: 101, buttons: 0, button: 2 });
  assert.deepEqual(m.calls, [action(m, "down"), action(m, "move", 40), action(m, "up", 45)]);
});

test("after the long-press slop, rapid MOVE events do not wait for IPC or a frame", async () => {
  const m = await mountMirror();
  m.setReply(() => new Promise(() => {}));
  m.pointer("onPointerDown");
  m.pointer("onPointerMove", { clientX: 85, button: -1 });
  for (const x of [86, 87, 110, 180]) {
    m.pointer("onPointerMove", { clientX: x, button: -1 });
  }
  m.pointer("onPointerUp", { clientX: 190 });
  assert.deepEqual(m.calls, [
    action(m, "down"), action(m, "move", 36), action(m, "move", 37), action(m, "move", 60),
    action(m, "move", 99), action(m, "up", 99)
  ]);
});

for (const type of ["onPointerCancel", "onLostPointerCapture", "onPointerUp"]) {
  test(`${type} ends once at the last good point when layout is gone`, async () => {
    const m = await mountMirror();
    m.pointer("onPointerDown");
    m.pointer("onPointerMove", { clientX: 100 });
    m.setRect({ left: 0, top: 0, width: 0, height: 0 });
    m.pointer(type, { clientX: 0, clientY: 0 });
    m.pointer("onLostPointerCapture");
    m.pointer("onPointerMove", { clientX: 110 });
    m.pointer("onPointerUp");
    assert.deepEqual(m.calls, [action(m, "down"), action(m, "move", 50), action(m, "up", 50)]);
    assert.equal(m.captured.size, 0);
  });
}

for (const [label, leave] of [
  ["window blur", m => m.window.dispatchEvent(new Event("blur"))],
  ["stage blur", m => m.stageBlur(null)],
  ["hidden document", m => {
    m.document.hidden = true;
    m.document.dispatchEvent(new Event("visibilitychange"));
  }]
]) {
  test(`${label} hands release to native once and clears local ownership`, async () => {
    const m = await mountMirror();
    m.pointer("onPointerDown");
    leave(m);
    assert.equal(m.captured.size, 0);
    m.pointer("onLostPointerCapture");
    m.pointer("onPointerMove", { clientX: 110 });
    m.pointer("onPointerUp");
    assert.deepEqual(m.calls, [action(m, "down"), ["release", m.requestId]]);
  });
}

test("a switch cleans up only the old contact and cannot retarget stale input or errors", async () => {
  const m = await mountMirror();
  const oldReplies = [];
  m.setReply(() => new Promise(resolve => oldReplies.push(resolve)));
  m.pointer("onPointerDown");
  m.select("b");
  m.pointer("onPointerMove", { clientX: 110 });
  m.pointer("onPointerUp");
  m.pointer("onPointerDown");
  m.wheel();
  m.pointer("onContextMenu", { button: 2 });
  assert.deepEqual(m.calls, [action(m, "down"), action(m, "up")]);
  assert.equal(m.captured.size, 0);

  oldReplies[0]({ ok: false, error: "control write failed" });
  await m.flush();
  assert.equal(m.dispatches.some(event => event.type === "feedback" && /control write failed/.test(event.value)), false);
  assert.equal(m.starts.at(-1).serial, "b");
  const next = m.open();
  assert.notEqual(next, m.requestId);
  oldReplies[1]({ ok: false, error: "control write failed" });
  await m.flush();
  assert.equal(m.dispatches.some(event => event.type === "feedback" && /control write failed/.test(event.value)), false);
  m.setReply(() => Promise.resolve({ ok: true }));
  m.pointer("onPointerMove", { clientX: 110 });
  m.pointer("onPointerUp");
  m.pointer("onLostPointerCapture");
  m.pointer("onPointerDown", { pointerId: 9 });
  m.pointer("onPointerUp", { pointerId: 9 });
  m.wheel();
  assert.deepEqual(m.calls.slice(2), [
    action(m, "down", 30, 50, next), action(m, "up", 30, 50, next), ["scroll", next, 30, 50, 2048, -4096]
  ]);
});

test("right and middle clicks send Back and Home without a finger touch", async () => {
  const m = await mountMirror();
  for (const [button, type] of [[2, "onContextMenu"], [1, "onAuxClick"]]) {
    let downPrevented = false;
    m.pointer("onPointerDown", { button, preventDefault: () => { downPrevented = true; } });
    assert.equal(downPrevented, true, "suppress browser actions such as middle-button autoscroll");
    m.pointer("onPointerUp", { button });
    m.pointer(type, { button });
  }
  assert.deepEqual(m.calls, [["key", m.requestId, 4], ["key", m.requestId, 3]]);
});

test("a replacement request does not accept coordinates until its own first frame", async () => {
  const m = await mountMirror();
  m.select("b");
  await m.flush();
  const next = m.open(false);
  m.present(m.requestId); // delayed output from the previous orientation/device
  m.pointer("onPointerDown");
  m.pointer("onPointerUp");
  m.wheel();
  assert.deepEqual(m.calls, []);

  m.present(next);
  m.pointer("onPointerDown");
  m.pointer("onPointerUp");
  assert.deepEqual(m.calls, [action(m, "down", 30, 50, next), action(m, "up", 30, 50, next)]);
});

test("opening or painting only the first frame never starts a retry reset timer", async () => {
  const m = await mountMirror(false);
  assert.equal(m.scheduledDelays.includes(8000), false);
  m.present(m.requestId);
  assert.equal(m.scheduledDelays.includes(8000), false);
});

test("binary transport errors retry with legacy video only for the active request", async () => {
  const m = await mountMirror(false, true);
  assert.equal(m.starts[0].binaryVideo, true);
  m.transportFailure(m.requestId);
  await m.flush();
  m.runTimer(800);
  await m.flush();
  assert.equal(m.starts.length, 2);
  assert.equal(m.starts[1].binaryVideo, false);
  assert.notEqual(m.starts[1].requestId, m.requestId);
  m.transportFailure(m.requestId);
  assert.equal(m.scheduledDelays.filter(delay => delay === 800).length, 1);
});
