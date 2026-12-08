import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
  type Dispatch,
  type KeyboardEvent as ReactKeyboardEvent,
  type PointerEvent as ReactPointerEvent,
  type WheelEvent as ReactWheelEvent
} from "react";
import { listen } from "@tauri-apps/api/event";
import { type ConsoleAction, type ConsoleState } from "../../consoleState";
import { mapViewportPoint, type Point } from "./viewport";
import {
  acceptsMirrorEvent,
  canForwardMirrorKey,
  isMirrorInputTarget,
  planMirrorReconnect,
  shouldFocusMirrorFromPopup,
  type MirrorRequestEvent
} from "./interaction";
import {
  createNativeSurface,
  destroyNativeSurface,
  expandPanel,
  nativeTapKey,
  nativeReleaseInputs,
  nativeScroll,
  nativeText,
  nativeTouch,
  NATIVE_SCRCPY_SERVER,
  getRendererMode,
  getFallbackReason,
  resizeNativeSurface,
  rotateDevice,
  setRendererMode,
  setScreenPower,
  startNativeScrcpy,
  stopNativeScrcpy
} from "../../hooks/useMedia";
import { listDevices, readDeviceInfo, type DeviceInfoView } from "../../hooks/useDevices";
import { deviceTransport } from "../devices/transport";
import { Icon, type IconName } from "../../components/Icon";
import { captureScreenshot, retryScreenshotCopy, showSavedMedia } from "../../hooks/useScreenshot";
import { recordScreen } from "../../hooks/useRecording";
import type { MirrorWorkspaceStatus } from "./workspaceStatus";
import {
  attachNativeVideo,
  type NativeVideoSession,
  type NativeVideoStats,
  type WebCodecsDiagnostics
} from "../../hooks/useNativeVideo";

// 渲染路径默认 WebCodecs Canvas（页面内绘制）：对齐与指针输入由浏览器天然
// 保证，无 airspace 问题。原生 D3D11 顶层 popup 覆盖层保留为实验项
// （localStorage.setItem("slate.native","1") 开启）——它绕过了 WebView2
// DirectComposition 盖住 WS_CHILD 的黑屏问题，但覆盖层与页面元素是两棵
// 窗口树，布局变化（滚动/缩放/侧栏折叠）会错位，且输入依赖命中测试穿透。
const USE_NATIVE_RENDERER = (() => {
  try {
    return window.localStorage.getItem("slate.native") === "1";
  } catch {
    return false;
  }
})();

// CSS 像素 → 物理像素：原生覆盖层用 Win32 物理坐标定位，高 DPI 屏（150% 缩放
// 等）下不乘 devicePixelRatio 会导致覆盖层位置/尺寸偏差。
const dprScale = (value: number) => Math.round(value * (window.devicePixelRatio || 1));

// DirectComposition 合成模式：视频在主窗合成树下层，需在页面根元素挖出与视频
// 对齐的矩形透明洞（见 styles.css body.dc-composition-video）。传 null 摘除。
const updateVideoHole = (rect: { left: number; top: number; width: number; height: number } | null) => {
  const body = document.body;
  if (!rect) {
    body.classList.remove("dc-composition-video");
    return;
  }
  body.classList.add("dc-composition-video");
  // 洞挖在未缩放的 body 上，getBoundingClientRect 的视口坐标可直接使用。
  body.style.setProperty("--dc-video-x", `${Math.round(rect.left)}px`);
  body.style.setProperty("--dc-video-y", `${Math.round(rect.top)}px`);
  body.style.setProperty("--dc-video-w", `${Math.round(rect.width)}px`);
  body.style.setProperty("--dc-video-h", `${Math.round(rect.height)}px`);
};

// Android 修饰键位（与 scrcpy META_STATE_* 一致），随 keycode 一起下发。
const META_SHIFT = 0x00000001;
const META_ALT = 0x00000002;
const META_CTRL = 0x00004000;
const META_META = 0x00010000;

// 物理键盘 → Android keycode（scrcpy 控制协议）。未列出的单字符走 inject text / 剪贴板粘贴。
// 字母/数字/符号也列入，供组合键（Ctrl+A 等）与游戏按键使用；无修饰时它们
// 仍优先走 inject_text（见 keydown 处理），保持文本输入体验。
const ANDROID_KEY_MAP: Record<string, number> = {
  Enter: 66,
  Backspace: 67,
  Delete: 112,
  Escape: 4,
  ArrowUp: 19,
  ArrowDown: 20,
  ArrowLeft: 21,
  ArrowRight: 22,
  Home: 3,
  End: 123,
  // 字母 A-Z → KEYCODE_A(29) .. KEYCODE_Z(54)
  ...Object.fromEntries("abcdefghijklmnopqrstuvwxyz".split("").map((ch, i) => [ch, 29 + i])),
  // 数字 0-9 → KEYCODE_0(7) .. KEYCODE_9(16)
  ...Object.fromEntries("0123456789".split("").map((ch, i) => [ch, 7 + i])),
  // 常用符号（key 为键盘实际 event.key）
  " ": 62,
  "-": 45,
  "=": 46,
  "[": 47,
  "]": 48,
  "\\": 49,
  ";": 74,
  "'": 75,
  ",": 55,
  ".": 56,
  "/": 76,
  "`": 68,
  F1: 131, F2: 132, F3: 133, F4: 134, F5: 135, F6: 136,
  F7: 137, F8: 138, F9: 139, F10: 140, F11: 141, F12: 142
};

interface Props {
  state: ConsoleState;
  dispatch: Dispatch<ConsoleAction>;
  videoOnly: boolean;
  liveMirrorSupported?: boolean;
  onWorkspaceStatus?: (status: MirrorWorkspaceStatus) => void;
  diagnosticsOpen?: boolean;
  onToggleDiagnostics?: () => void;
}

type MediaFeedback = {
  serial: string;
  kind: "screenshot" | "recording";
  message: string;
  short: string;
  path?: string;
  retryCopy?: boolean;
};

interface TouchGesture {
  pointerId: number;
  canvas: HTMLCanvasElement;
  requestId: string;
  lastPoint: Point;
  pressStart: Point | null;
}

export function MirrorPanel({ state, dispatch, videoOnly, liveMirrorSupported, onWorkspaceStatus,
  diagnosticsOpen, onToggleDiagnostics }: Props) {
  const feedback = (value: string) => dispatch({ type: "feedback", value });
  const pushEvent = (name: string, detail: string, time: string) =>
    dispatch({ type: "push-event", value: { name, detail, time } });
  const screenRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  // 布局 generation：视频尺寸或画布变化时递增，用于拒绝针对旧布局计算的点击。
  const layoutGeneration = useRef(0);
  const detachVideoRef = useRef<(() => void) | null>(null);
  const legacyWebVideoRef = useRef(false);
  const touchRef = useRef<TouchGesture | null>(null);
  const clearTouch = () => {
    const touch = touchRef.current;
    if (!touch) return;
    // Capture release can produce lostpointercapture; it must not end this touch again.
    touchRef.current = null;
    if (touch.canvas.hasPointerCapture(touch.pointerId)) touch.canvas.releasePointerCapture(touch.pointerId);
  };
  // 合成模式的透明洞要等第一帧呈递后再打开，避免启动瞬间露出桌面。
  const pendingHoleRef = useRef<{ left: number; top: number; width: number; height: number } | null>(null);
  const serialRef = useRef<string | null>(null);
  const selectedSerialRef = useRef(state.selectedSerial);
  selectedSerialRef.current = state.selectedSerial;
  const activeRequestRef = useRef<string | null>(null);
  const presentedRequestRef = useRef<string | null>(null);
  const listenerScopeRef = useRef<symbol | null>(null);
  const stopIntentRef = useRef(0);
  const lastLocalInteractionAtRef = useRef(0);
  const retryStartAfterListenRef = useRef(false);
  const stopTaskRef = useRef<Promise<boolean> | null>(null);
  // 断流自动重连：attempts 计数（首帧后存活 8s 再重置），embedRef 指向最新
  // embedRealDevice，避免事件监听闭包捕获旧渲染的函数。
  const reconnectRef = useRef({ attempts: 0, timer: 0 });
  const embedRef = useRef<() => Promise<void>>(async () => {});
  // 用户手动停止投屏的设备序列号：阻止"停止后又被自动投屏拉起"，改选别台设备时失效。
  const manualStopRef = useRef<string | null>(null);
  // 最近一次下发给后端的表面矩形（x,y,w,h 字符串），布局同步 effect 与强制
  // 重同步共用：矩形未变时不重复 resizeNativeSurface，避免多余 ResizeBuffers。
  const surfaceKeyRef = useRef("");
  const [embedded, setEmbedded] = useState(false);
  const [frameReady, setFrameReady] = useState(false);
  const [nativeListenersReady, setNativeListenersReady] = useState(false);
  const [listenerAttempt, setListenerAttempt] = useState(0);
  const [listenerFailed, setListenerFailed] = useState(false);
  const [recordingTarget, setRecordingTarget] = useState<string | null>(null);
  const [captureBusy, setCaptureBusy] = useState(false);
  const captureLock = useRef(false);
  const recordingLock = useRef(false);
  const [mediaFeedback, setMediaFeedback] = useState<Partial<Record<MediaFeedback["kind"], MediaFeedback>>>({});
  const [mediaActionBusy, setMediaActionBusy] = useState(false);
  const [railMore, setRailMore] = useState(false);
  const [streamInfo, setStreamInfo] = useState<Pick<MirrorWorkspaceStatus, "renderer" | "profile"> | null>(null);
  const [connectionNotice, setConnectionNotice] = useState<{
    serial: string | null; phase: "connecting" | "retrying" | "failed"; error: string | null;
  } | null>(null);
  const [videoSession, setVideoSession] = useState<NativeVideoSession | null>(null);
  const videoStatsRef = useRef<NativeVideoStats | null>(null);
  const diagRef = useRef<WebCodecsDiagnostics | null>(null);
  const diagnosticsVisibleRef = useRef(false);
  diagnosticsVisibleRef.current = !!diagnosticsOpen && !videoOnly;
  // Keep incoming telemetry available for diagnostics without repainting the
  // workspace on stats ticks when the user hasn't opened diagnostics.
  const [, refreshDiagnostics] = useState(0);
  const [textInputOpen, setTextInputOpen] = useState(false);
  const [textInput, setTextInput] = useState("");
  const textOpener = useRef<HTMLButtonElement | null>(null);
  const [screenOn, setScreenOn] = useState(true);
  const [deviceHeader, setDeviceHeader] = useState<{ serial: string; info: DeviceInfoView }>();

  // 顶栏跟随真实选中设备：读取型号/系统版本用于展示。
  useEffect(() => {
    const serial = state.selectedSerial;
    if (!serial) return;
    let cancelled = false;
    readDeviceInfo(serial)
      .then(info => { if (!cancelled) setDeviceHeader({ serial, info }); })
      .catch(() => { /* 读取失败仅影响顶栏文案 */ });
    return () => { cancelled = true; };
  }, [state.selectedSerial]);

  const serial = state.selectedSerial;
  const headerInfo = deviceHeader?.serial === serial ? deviceHeader?.info : undefined;
  const recordingBusy = recordingTarget !== null;
  const recordingLabel = !recordingBusy ? "录制10秒"
    : recordingTarget === serial ? "正在处理录制…" : "其他设备的录制尚未完成";
  const transport = serial ? deviceTransport(serial) : null;
  const headerTitle = headerInfo?.model?.trim() || serial || "未连接设备";
  const headerSubtitle = serial
    ? [
        headerInfo?.release ? `Android ${headerInfo.release}` : null,
        headerInfo?.apiLevel ? `API ${headerInfo.apiLevel}` : null,
        transport
      ]
        .filter(Boolean)
        .join(" · ")
    : "连接 USB 真机或启动模拟器";
  const streamMatches = !!activeRequestRef.current && !!serialRef.current
    && (!serial || serialRef.current === serial);
  const notice = connectionNotice?.serial === serial ? connectionNotice : null;
  const workspacePhase = liveMirrorSupported === false ? "unsupported"
    : streamMatches && embedded && frameReady ? "ready"
    : notice?.phase ?? (streamMatches && embedded ? "connecting" : "idle");
  const workspaceFrameReady = streamMatches && frameReady;
  const workspaceControlReady = streamMatches && videoSession?.requestId === activeRequestRef.current;
  const workspaceRenderer = streamMatches ? streamInfo?.renderer ?? null : null;
  const workspaceProfile = streamMatches ? streamInfo?.profile ?? null : null;
  const workspaceError = notice?.error ?? null;
  useEffect(() => {
    setTextInputOpen(false);
    setTextInput("");
    setScreenOn(true);
    textOpener.current = null;
  }, [serial]);
  useEffect(() => {
    onWorkspaceStatus?.({
      serial, phase: workspacePhase, frameReady: workspaceFrameReady,
      controlReady: workspaceControlReady, renderer: workspaceRenderer,
      profile: workspaceProfile, error: workspaceError
    });
  }, [serial, workspacePhase, workspaceFrameReady, workspaceControlReady,
    workspaceRenderer, workspaceProfile, workspaceError, onWorkspaceStatus]);

  const stopTransport = () => {
    const requestId = activeRequestRef.current;
    activeRequestRef.current = null;
    presentedRequestRef.current = null;
    detachVideoRef.current?.();
    detachVideoRef.current = null;
    pendingHoleRef.current = null;
    surfaceKeyRef.current = "";
    clearTouch(); // Stream teardown releases any native contacts for this request.
    const stage = screenRef.current;
    if (stage && document.activeElement === stage) stage.blur();
    updateVideoHole(null);
    if (stopTaskRef.current) return stopTaskRef.current;
    const task = (async () => {
      const stopped = await stopNativeScrcpy(requestId);
      await destroyNativeSurface();
      return stopped;
    })().finally(() => { stopTaskRef.current = null; });
    stopTaskRef.current = task;
    return task;
  };

  const clearVideoState = () => {
    setEmbedded(false);
    setFrameReady(false);
    setVideoSession(null);
    videoStatsRef.current = null;
    diagRef.current = null;
    setStreamInfo(null);
  };

  const queueReconnect = (failedSerial: string | null, message: string) => {
    const retry = reconnectRef.current;
    window.clearTimeout(retry.timer);
    const plan = planMirrorReconnect(failedSerial, selectedSerialRef.current, retry.attempts);
    if (plan.kind === "switch") {
      retry.attempts = 0;
      serialRef.current = null;
      setConnectionNotice(null);
    } else if (plan.kind === "retry") {
      retry.attempts = plan.attempt;
      setConnectionNotice({ serial: failedSerial, phase: "retrying", error: message });
      feedback(`投屏流中断 · ${message} · 自动重连（${plan.attempt}/2）…`);
    } else {
      retry.timer = 0;
      manualStopRef.current = failedSerial;
      setConnectionNotice({ serial: failedSerial, phase: "failed", error: message });
      feedback(`投屏流中断 · ${message} · 自动重连未成功，请手动重启投屏`);
      return;
    }
    retry.timer = window.setTimeout(() => {
      retry.timer = 0;
      void embedRef.current();
    }, 800);
  };

  const onStreamFailed = (requestId: string, message: string) => {
    if (!acceptsMirrorEvent(activeRequestRef.current, { requestId })) return;
    void stopTransport();
    clearVideoState();
    queueReconnect(serialRef.current, message);
  };

  const onFirstVideoFrame = (requestId: string) => {
    if (activeRequestRef.current !== requestId || presentedRequestRef.current === requestId) return;
    presentedRequestRef.current = requestId;
    setFrameReady(true);
  };

  const onVideoPlaybackStable = (requestId: string) => {
    // Only a later successful paint/present can restore the budget. A stream
    // that opens or paints once and then stalls must exhaust its retries.
    if (activeRequestRef.current === requestId && presentedRequestRef.current === requestId) {
      reconnectRef.current.attempts = 0;
    }
  };

  const embedRealDeviceImpl = async (scope: symbol, stopIntent: number) => {
    const canvas = canvasRef.current;
    if (!canvas) {
      feedback("未找到视频画布，无法启动真机视频");
      return;
    }

    // 未指定设备时才回退到首个可用设备；不得悄悄控制其他设备。
    const discovered = await listDevices().catch(() => []);
    const listening = () => listenerScopeRef.current === scope && stopIntentRef.current === stopIntent;
    if (!listening()) return;
    let serial = selectedSerialRef.current;
    // 断流自动重连必须回到原来那台设备：投屏期间用户在设备列表里的选择
    // 可能已变化，不能让重连悄悄改投别的设备（serialRef 保留着断流的序列号；
    // 手动停止/切设备时它已被清空，不影响正常选择）。
    const retrySerial = reconnectRef.current.attempts > 0 ? serialRef.current : null;
    if (retrySerial && (!serial || serial === retrySerial)) serial = retrySerial;
    if (serial && !discovered.some(device => device.serial === serial && device.usable)) {
      const message = `设备 ${serial} 当前不可用 · 未切换到其他设备`;
      if (serial === retrySerial) queueReconnect(serial, message);
      else {
        setConnectionNotice({ serial, phase: "failed", error: message });
        feedback(message);
      }
      return;
    }
    if (!serial) {
      const usable = discovered.find(device => device.usable);
      if (!usable) {
        feedback("未发现可用的 ADB 设备 · 请连接并授权真机");
        return;
      }
      serial = usable.serial;
    }
    if (manualStopRef.current === serial) manualStopRef.current = null;
    serialRef.current = serial;
    const requestId = crypto.randomUUID();

    detachVideoRef.current?.();
    detachVideoRef.current = null;
    setVideoSession(null);
    videoStatsRef.current = null;
    diagRef.current = null;

    let stream = null;
    const startStream = async (binaryVideo = false) => {
      if (!listening()) return null;
      activeRequestRef.current = requestId;
      const result = await startNativeScrcpy(serial, NATIVE_SCRCPY_SERVER, requestId, binaryVideo);
      if (!result && activeRequestRef.current === requestId) activeRequestRef.current = null;
      return result;
    };
    // 注意：原生分支成功时不会走下面的回退分支，所以初始值必须是 D3D11，
    // 否则状态栏会把成功的原生会话误报成 "WebCodecs"。
    let renderer = USE_NATIVE_RENDERER ? "D3D11" : "WebCodecs";

    if (USE_NATIVE_RENDERER) {
      const rect = screenRef.current?.getBoundingClientRect();
      if (rect && rect.width > 0 && rect.height > 0) {
        const x = dprScale(rect.left);
        const y = dprScale(rect.top);
        const width = dprScale(rect.width);
        const height = dprScale(rect.height);
        // 环境变量已指定合成模式时保留（后端按 DEVICE_CONSOLE_RENDERER 初始化），
        // 否则显式走原生 popup。
        const currentMode = await getRendererMode();
        const composition = currentMode === "nativeComposition";
        await setRendererMode(composition ? currentMode : "nativePrimary");
        if (composition) renderer = "D3D11-DComp";
        const surface = await createNativeSurface(x, y, width, height);
        // 合成失败回落到 popup 时状态栏如实显示（回退原因已写入后端）。
        if (surface && composition && (await getFallbackReason())) {
          renderer = "D3D11-popup";
        }
        if (surface) {
          await resizeNativeSurface(x, y, width, height);
          // 真合成（非回落 popup）才准备挖洞：popup 弹窗在页面之上，挖洞会透视桌面。
          // 等第一帧呈递事件再真正打开，避免启动瞬间露出桌面。
          if (renderer === "D3D11-DComp") pendingHoleRef.current = rect;
          stream = await startStream();
          if (stream && activeRequestRef.current !== requestId) return;
        }
      }
      if (!stream) {
        pendingHoleRef.current = null;
        updateVideoHole(null);
        await destroyNativeSurface();
      }
    }

    if (!stream) {
      renderer = "WebCodecs";
      await setRendererMode("webCodecsFallback");
      await destroyNativeSurface();
      let playback: Awaited<ReturnType<typeof attachNativeVideo>>;
      try {
        playback = await attachNativeVideo(canvas, requestId, {
          onFirstFrame: () => onFirstVideoFrame(requestId),
          onPlaybackStable: () => onVideoPlaybackStable(requestId),
          onDiagnostics: (value) => {
            if (activeRequestRef.current !== requestId) return;
            diagRef.current = value;
            if (diagnosticsVisibleRef.current) refreshDiagnostics(revision => revision + 1);
          },
          onPlaybackError: reason => onStreamFailed(requestId, reason),
          onTransportError: reason => {
            if (activeRequestRef.current !== requestId) return;
            legacyWebVideoRef.current = true;
            onStreamFailed(requestId, `${reason} · 改用兼容传输`);
          }
        });
        if (!listening()) {
          playback.detach();
          return;
        }
        detachVideoRef.current = playback.detach;
      } catch (error) {
        if (listening()) setConnectionNotice({ serial, phase: "failed", error: "无法初始化视频显示" });
        feedback(`WebCodecs 初始化失败 · ${String(error)}`);
        return;
      }
      stream = await startStream(!legacyWebVideoRef.current);
      if (stream && activeRequestRef.current !== requestId) return;
      if (stream?.webBinary) playback.startBinary();
    }

    if (!stream) {
      detachVideoRef.current?.();
      detachVideoRef.current = null;
      if (!listening()) return;
      const message = "H.264 视频流启动失败 · 请检查 ADB 与 scrcpy server";
      if (serial === retrySerial) queueReconnect(serial, message);
      else {
        setConnectionNotice({ serial, phase: "failed", error: message });
        feedback(message);
      }
      return;
    }
    setEmbedded(true);
    setStreamInfo({ renderer, profile: stream.profile ?? null });
    setConnectionNotice(null);
    pushEvent("start_mirror", `${serial} · ${renderer}`, "实时");
    feedback(`${renderer}投屏会话 · ${serial} · 画面就绪后可点击或使用键盘`);
  };
  // 并发护栏：用户连点、F9、自动重连与切设备 effect 撞车时，重叠的 embed
  // 会销毁重建覆盖层与流（建窗+D3D11 初始化是重操作），直接丢弃后来者。
  const embeddingRef = useRef(false);
  const embedRealDevice = async () => {
    if (liveMirrorSupported === false) {
      feedback("当前平台尚未接入实时投屏 · Android 设备工具需本机 ADB");
      return;
    }
    const scope = listenerScopeRef.current;
    if (listenerFailed) {
      retryStartAfterListenRef.current = true;
      setListenerFailed(false);
      setListenerAttempt((attempt) => attempt + 1);
      return;
    }
    if (!scope || !nativeListenersReady || embeddingRef.current || activeRequestRef.current) return;
    const stopIntent = stopIntentRef.current;
    embeddingRef.current = true;
    setConnectionNotice(current => current?.phase === "retrying" ? current
      : { serial: selectedSerialRef.current, phase: "connecting", error: null });
    try {
      await stopTaskRef.current;
      if (listenerScopeRef.current === scope && stopIntentRef.current === stopIntent) {
        await embedRealDeviceImpl(scope, stopIntent);
      }
    } finally {
      embeddingRef.current = false;
    }
  };
  embedRef.current = embedRealDevice;

  // manual=true 表示用户主动点停（区别于切设备时的程序化停流）：记住该设备，
  // 自动投屏 effect 不再拉起它，直到用户改选别的设备。
  const stopRealDevice = async (manual = false) => {
    const stoppedSerial = serialRef.current;
    // During a switch the UI can already show the new selection while the
    // previous device still owns the stream. Stop must suppress that queued start too.
    if (manual) {
      stopIntentRef.current += 1;
      manualStopRef.current = selectedSerialRef.current ?? stoppedSerial;
    }
    window.clearTimeout(reconnectRef.current.timer);
    reconnectRef.current = { attempts: 0, timer: 0 };
    serialRef.current = null;
    const stopTask = stopTransport();
    clearVideoState();
    setConnectionNotice(null);
    const streamStopped = await stopTask;
    pushEvent("stop_mirror", stoppedSerial ?? "已断开", "实时");
    feedback(streamStopped ? "投屏已停止" : "投屏已停止 · 视频流此前已断开");
  };

  // 投屏中切换左侧设备 → 自动把镜像切到新设备（停旧流、起新流）。
  const switchingRef = useRef(false);
  useEffect(() => {
    const target = state.selectedSerial;
    if (!embedded || !target || target === serialRef.current || switchingRef.current) return;
    const previousRequestId = activeRequestRef.current;
    let superseded = false;
    void (async () => {
      // Probe before taking the switch slot so a new selection can supersede
      // this probe. Stop invalidates the captured stream immediately.
      const discovered = await listDevices().catch(() => []);
      if (superseded || switchingRef.current || activeRequestRef.current !== previousRequestId
        || selectedSerialRef.current !== target
        || !discovered.some(device => device.serial === target && device.usable)) return;
      switchingRef.current = true;
      try {
        feedback(`正在切换到设备 ${target} …`);
        await stopRealDevice();
        const newestTarget = selectedSerialRef.current;
        if (newestTarget && manualStopRef.current !== newestTarget) await embedRef.current();
      } finally {
        switchingRef.current = false;
      }
    })();
    return () => { superseded = true; };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [state.selectedSerial, embedded]);

  // 设备连接/选中后默认自动开始投屏，无需再点"启动投屏"按钮。
  // 例外：用户手动停止过的设备不自动拉起（manualStopRef），改选另一台设备时恢复自动投屏。
  useEffect(() => {
    if (!nativeListenersReady || liveMirrorSupported === false) return;
    if (retryStartAfterListenRef.current) {
      retryStartAfterListenRef.current = false;
      void embedRef.current();
      return;
    }
    const target = state.selectedSerial;
    if (!target || embedded || embeddingRef.current || switchingRef.current) return;
    if (reconnectRef.current.timer && serialRef.current === target) return;
    if (serialRef.current && serialRef.current !== target) {
      window.clearTimeout(reconnectRef.current.timer);
      reconnectRef.current.timer = 0;
      reconnectRef.current.attempts = 0;
    }
    if (manualStopRef.current === target) return;
    void embedRef.current();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [nativeListenersReady, liveMirrorSupported, state.selectedSerial, embedded]);

  // clampOutside：move/up 时指针可能已拖出画面（含黑边），把点夹回视频区域边缘，
  // 保证手势收尾的 UP 一定送达设备，避免"滑出一半卡死"。down 仍要求点必须在画面内。
  const nativePoint = (
    event: { currentTarget: HTMLCanvasElement; clientX: number; clientY: number },
    clampOutside = false
  ) => {
    const width = videoSession?.width ?? videoStatsRef.current?.width ?? 1080;
    const height = videoSession?.height ?? videoStatsRef.current?.height ?? 2340;
    const rect = event.currentTarget.getBoundingClientRect();
    try {
      return mapViewportPoint(
        { x: event.clientX, y: event.clientY },
        { x: rect.left, y: rect.top, width: rect.width, height: rect.height },
        { width, height },
        layoutGeneration.current,
        layoutGeneration.current,
        clampOutside
      );
    } catch {
      return null;
    }
  };

  const handleCapture = async () => {
    const serial = serialRef.current;
    if (!embedded || !activeRequestRef.current || !serial || !isMirrorInputTarget(serial, selectedSerialRef.current)) {
      feedback("请先投屏到当前设备，再截取原图");
      return;
    }
    if (captureLock.current) return;
    captureLock.current = true;
    setCaptureBusy(true);
    const report = (data: Omit<MediaFeedback, "serial" | "kind">) => {
      setMediaFeedback(previous => ({ ...previous, screenshot: { ...data, serial, kind: "screenshot" } }));
      if (selectedSerialRef.current === serial) feedback(data.message);
    };
    report({ short: "截图中", message: "正在截取原分辨率画面…" });
    try {
      const shot = await captureScreenshot(serial);
      pushEvent("take_screenshot", `${shot.width}×${shot.height} · 已保存`, "刚完成");
      report({
        short: shot.clipboardCopied ? "已复制" : "已保存",
        message: `截图已保存 · ${shot.clipboardCopied ? "已复制到剪贴板" : "未复制到剪贴板"} · ${shot.width}×${shot.height}`,
        path: shot.path,
        retryCopy: shot.clipboardCopied !== true
      });
    } catch (error) {
      report({ short: "未成功", message: `截图失败 · ${String(error)}` });
    } finally {
      captureLock.current = false;
      setCaptureBusy(false);
    }
  };

  const handleRecord = async () => {
    const serial = serialRef.current;
    if (!embedded || !serial || !isMirrorInputTarget(serial, selectedSerialRef.current)) {
      feedback("请先投屏到当前设备，再开始录制");
      return;
    }
    if (recordingLock.current) return;
    recordingLock.current = true;
    setRecordingTarget(serial);
    const report = (data: Omit<MediaFeedback, "serial" | "kind">) => {
      setMediaFeedback(previous => ({ ...previous, recording: { ...data, serial, kind: "recording" } }));
      if (selectedSerialRef.current === serial) feedback(data.message);
    };
    // The backend chooses the recorder. Do not repeat capability probing or
    // invent an exact capture countdown before the backend confirms a start.
    report({ short: "处理中", message: "正在处理 10 秒录制 · 准备与保存可能额外耗时" });
    try {
      const result = await recordScreen(serial, 10);
      const segmentNote = result.segments.length > 1 ? ` · ${result.segments.length} 段（方向变化分段）` : "";
      pushEvent("record_screen", `${result.seconds}s · ${result.channel} · ${Math.round(result.bytes / 1024)}KB`, "刚完成");
      report({ short: "已保存", message: `录制已保存 · ${Math.round(result.bytes / 1024)} KB${segmentNote}`, path: result.path });
    } catch (error) {
      report({ short: "未成功", message: `录制失败 · ${String(error)}` });
    } finally {
      recordingLock.current = false;
      setRecordingTarget(null);
    }
  };

  const actOnMedia = async (action: "copy" | "open" | "reveal", result: MediaFeedback) => {
    if (!result.path || mediaActionBusy) return;
    setMediaActionBusy(true);
    try {
      if (action === "copy") {
        await retryScreenshotCopy(result.path);
        setMediaFeedback(current => current[result.kind]?.path === result.path
          ? { ...current, [result.kind]: { ...result, short: "已复制", message: "原图已复制到剪贴板", retryCopy: false } }
          : current);
      } else {
        await showSavedMedia(result.path, result.kind, action === "reveal");
      }
    } catch (error) {
      const message = `${action === "copy" ? "复制" : "打开"}失败 · ${String(error)}`;
      setMediaFeedback(current => current[result.kind]?.path === result.path
        ? { ...current, [result.kind]: { ...result, message, short: "再试" } } : current);
    } finally {
      setMediaActionBusy(false);
    }
  };

  const stillTargetsMirror = (requestId: string) =>
    activeRequestRef.current === requestId && isMirrorInputTarget(serialRef.current, selectedSerialRef.current);
  const pointerInputRequest = () => {
    const requestId = activeRequestRef.current;
    return embedded && requestId && videoSession?.requestId === requestId
      && presentedRequestRef.current === requestId && stillTargetsMirror(requestId)
      ? requestId : null;
  };

  // Keep dispatch synchronous up to IPC, with no rAF or waiting between moves, for Android fling.
  const sendTouch = async (touch: TouchGesture, action: "down" | "move" | "up", point: Point) => {
    const { requestId } = touch;
    // The DOM ID is only for local ownership. The scrcpy GUI contact remains ID 0.
    const result = await nativeTouch(requestId, action, point.x, point.y, 0);
    if (!result.ok && stillTargetsMirror(requestId)) {
      if (action === "down" && touchRef.current === touch) clearTouch();
      if (/control|not connected|write/i.test(result.error)) {
        onStreamFailed(requestId, result.error);
      } else {
        feedback(`设备触摸注入失败 · ${result.error}`);
      }
    }
  };

  const startTouch = (event: ReactPointerEvent<HTMLCanvasElement>) => {
    screenRef.current?.focus({ preventScroll: true });
    const requestId = pointerInputRequest();
    if (!requestId) return;
    if (event.button === 1 || event.button === 2) {
      event.preventDefault(); // Keep browser actions (e.g. middle-button autoscroll) out of the mirror.
      return;
    }
    if (event.button !== 0 || touchRef.current) return;
    const point = nativePoint(event);
    if (!point) return;
    const canvas = event.currentTarget;
    try {
      canvas.setPointerCapture(event.pointerId);
    } catch {
      return;
    }
    // Don't start a remote contact if the browser couldn't capture the pointer.
    if (!canvas.hasPointerCapture(event.pointerId)) return;
    event.preventDefault();
    const touch: TouchGesture = {
      pointerId: event.pointerId,
      canvas,
      requestId,
      lastPoint: point,
      pressStart: { x: event.clientX, y: event.clientY }
    };
    touchRef.current = touch;
    void sendTouch(touch, "down", point);
  };

  const ownedTouch = (event: ReactPointerEvent<HTMLCanvasElement>) => {
    const touch = touchRef.current;
    return touch?.pointerId === event.pointerId && touch.canvas === event.currentTarget ? touch : null;
  };

  const endTouch = (touch: TouchGesture, point = touch.lastPoint) => {
    clearTouch();
    // Allow only cleanup of the same installed request, not input into its replacement.
    if (activeRequestRef.current === touch.requestId) void sendTouch(touch, "up", point);
  };

  const finishTouch = (event: ReactPointerEvent<HTMLCanvasElement>, cancelled = false) => {
    const touch = ownedTouch(event);
    if (!touch) return;
    event.preventDefault();
    const point = !cancelled && pointerInputRequest() === touch.requestId ? nativePoint(event, true) : null;
    endTouch(touch, point ?? touch.lastPoint);
  };

  const moveTouch = (event: ReactPointerEvent<HTMLCanvasElement>) => {
    const touch = ownedTouch(event);
    if (!touch) return;
    if (pointerInputRequest() !== touch.requestId) {
      endTouch(touch);
      return;
    }
    // A chorded mouse reports the primary release via pointermove, not pointerup.
    if (event.pointerType === "mouse" && event.button === 0 && (event.buttons & 1) === 0) {
      finishTouch(event);
      return;
    }
    if (touch.pressStart) {
      const dx = event.clientX - touch.pressStart.x;
      const dy = event.clientY - touch.pressStart.y;
      if (dx * dx + dy * dy < 36) return; // Ignore <6 CSS px of long-press jitter.
    }
    const point = nativePoint(event, true);
    if (!point) return;
    event.preventDefault();
    touch.pressStart = null;
    touch.lastPoint = point;
    void sendTouch(touch, "move", point);
  };

  useLayoutEffect(() => {
    const touch = touchRef.current;
    // Selection can change before the asynchronous stop/start completes.
    if (touch && pointerInputRequest() !== touch.requestId) endTouch(touch);
  });

  // 滚轮逐事件直发，量纲对齐 scrcpy 官方 v5.0.1：
  //   SDL 一个鼠标档位 event->y = ±1 → 消息 vscroll = ±1（协议范围 [-16,16]）
  //   → 序列化除以 16 → wire 0.0625 → server 解码乘回 16 → AXIS_VSCROLL = ±1。
  // 我们的 inject_scroll 收 16.16 定点（65536 = wire 满幅 = AXIS 16），因此
  // 一个档位（浏览器 deltaY=100）只能发 65536/16 = 4096；之前发满幅是 16 倍，
  // 才会一下滚到底。触控板的小 delta 按比例累加，与 scrcpy 的分数值一致。
  const SCRCPY_SCROLL_UNIT = 65536 / 16; // 一个滚轮档 = AXIS ±1
  const sendWheel = (event: ReactWheelEvent<HTMLCanvasElement>) => {
    const requestId = pointerInputRequest();
    if (!requestId) return;
    event.preventDefault();
    const point = nativePoint(event);
    if (!point) return;
    const unit = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? 600 : 1;
    // 向下滚 deltaY>0 → 内容下移取负；100px = 一个鼠标档位。
    const norm = (value: number) =>
      Math.max(-1, Math.min(1, -value / 100)) * SCRCPY_SCROLL_UNIT;
    void nativeScroll(requestId, point.x, point.y, norm(event.deltaX * unit), norm(event.deltaY * unit));
  };

  const tapKey = async (keycode: number, label: string, onOk?: () => void) => {
    const requestId = activeRequestRef.current;
    if (!embedded || !requestId || !stillTargetsMirror(requestId)) {
      feedback("请先启动真机视频");
      return;
    }
    const sent = await nativeTapKey(requestId, keycode);
    if (!stillTargetsMirror(requestId)) return;
    if (sent) onOk?.();
    feedback(sent ? `${label} 已提交` : `${label} 提交失败`);
  };

  // 真实设备控制操作（需投屏中）：统一做 embedded 校验与结果反馈。
  const runDeviceAction = async (label: string, fn: (requestId: string) => Promise<boolean>) => {
    const requestId = activeRequestRef.current;
    if (!embedded || !requestId || !stillTargetsMirror(requestId)) {
      feedback("请先启动真机视频");
      return;
    }
    const ok = await fn(requestId);
    if (stillTargetsMirror(requestId)) feedback(ok ? `${label}已提交` : `${label}失败`);
  };

  const closeText = () => {
    setTextInputOpen(false);
    const trigger = textOpener.current;
    textOpener.current = null;
    if (trigger?.isConnected && !trigger.disabled && trigger.getClientRects().length) {
      trigger.focus({ preventScroll: true });
    }
  };

  const submitText = async () => {
    const requestId = activeRequestRef.current;
    if (!embedded || !requestId || !stillTargetsMirror(requestId)) {
      feedback("请先启动真机视频");
      return;
    }
    const value = textInput.trim();
    if (!value) {
      feedback("请输入要注入的文本");
      return;
    }
    const ok = await nativeText(requestId, value);
    if (!stillTargetsMirror(requestId)) return;
    feedback(ok ? "文本已提交" : "文本提交失败");
    if (ok) {
      setTextInput("");
      closeText();
    }
  };

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "F9" || event.defaultPrevented || event.isComposing || embedded || !nativeListenersReady) return;
      event.preventDefault();
      void embedRealDevice();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  });

  useEffect(() => {
    if (state.viewMode !== "compact") return;
    const onCaptureShortcut = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing || event.keyCode === 229
        || !event.ctrlKey || !event.shiftKey || event.altKey || event.metaKey
        || event.key.toLowerCase() !== "s") return;
      const focused = event.target;
      if (focused instanceof HTMLElement
        && (focused.isContentEditable || focused.closest("input, textarea, select"))) return;
      // This belongs to Slate, not the focused Android screen.
      event.preventDefault();
      event.stopPropagation();
      if (!event.repeat) void handleCapture();
    };
    window.addEventListener("keydown", onCaptureShortcut, true);
    return () => window.removeEventListener("keydown", onCaptureShortcut, true);
  });

  // 键盘只在投屏舞台取得焦点时工作，不干扰 Inspector、工具按钮或系统输入法。
  const onMirrorKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    const requestId = activeRequestRef.current;
    const inputStillTargetsDevice = () =>
      activeRequestRef.current === requestId && isMirrorInputTarget(serialRef.current, selectedSerialRef.current);
    if (!requestId || !videoSession || !inputStillTargetsDevice() || !canForwardMirrorKey(embedded && !textInputOpen, {
      target: event.target,
      currentTarget: event.currentTarget,
      key: event.key,
      defaultPrevented: event.defaultPrevented,
      isComposing: event.nativeEvent.isComposing,
      keyCode: event.nativeEvent.keyCode
    })) return;
    if (event.getModifierState("AltGraph") && event.key.length === 1) {
      event.preventDefault();
      void nativeText(requestId, event.key);
      return;
    }
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "v") {
      event.preventDefault();
      const stage = event.currentTarget;
      if (!navigator.clipboard) {
        feedback("无法读取系统剪贴板 · 请用注入文本框");
        return;
      }
      void navigator.clipboard.readText().then((text) => {
        if (!inputStillTargetsDevice() || document.activeElement !== stage || !document.hasFocus()) return;
        if (text) void nativeText(requestId, text);
        else feedback("系统剪贴板为空");
      }).catch(() => {
        if (activeRequestRef.current === requestId && document.activeElement === stage) {
          feedback("无法读取系统剪贴板 · 请用注入文本框");
        }
      });
      return;
    }
    let meta = 0;
    if (event.shiftKey) meta |= META_SHIFT;
    if (event.altKey) meta |= META_ALT;
    if (event.ctrlKey) meta |= META_CTRL;
    if (event.metaKey) meta |= META_META;
    const keycode = ANDROID_KEY_MAP[event.key] ?? ANDROID_KEY_MAP[event.key.toLowerCase()];
    if (keycode !== undefined && (meta !== 0 || event.key.length !== 1)) {
      event.preventDefault();
      void nativeTapKey(requestId, keycode, meta);
      return;
    }
    if (event.key.length === 1 && !event.ctrlKey && !event.metaKey && !event.altKey) {
      event.preventDefault();
      void nativeText(requestId, event.key);
    }
  };

  const releaseMirrorInputs = () => {
    // Native release also covers keys and popup input. Don't submit a second GUI UP.
    clearTouch();
    const requestId = activeRequestRef.current;
    if (embedded && requestId) void nativeReleaseInputs(requestId);
  };

  useEffect(() => {
    const onVisibilityChange = () => {
      if (document.hidden) releaseMirrorInputs();
    };
    window.addEventListener("blur", releaseMirrorInputs);
    document.addEventListener("visibilitychange", onVisibilityChange);
    return () => {
      window.removeEventListener("blur", releaseMirrorInputs);
      document.removeEventListener("visibilitychange", onVisibilityChange);
    };
  }, [embedded]);

  // 原生覆盖层与页面元素是两棵窗口树，布局一变就错位。除依赖变化外，持续
  // 监听画布尺寸（ResizeObserver）、滚动与窗口 resize，rAF 节流同步覆盖层
  // 位置。React 状态未捕获的布局变化（侧栏折叠动画、容器滚动等）也能跟随。
  useLayoutEffect(() => {
    if (!embedded || !USE_NATIVE_RENDERER) return;
    const target = screenRef.current;
    if (!target) return;
    let raf = 0;
    // 窗口尺寸是整数像素、视频宽高比不是——等比适配后舞台上下或左右必然剩
    // 1-3px 残差，露出 .dc-mirror-space 的黑底，看起来就是"黑条"。等比适配
    // 只会让其中一轴留余量，因此两轴各自独立判定：某轴残差在容差内就贴合
    // 舞台该轴，把残差吸收成远小于 1% 的拉伸（肉眼不可见，观感与 scrcpy
    // "窗口即画面"一致）；另一轴仍可能保留真正的 letterbox（最大化等窗口
    // 比例明显偏离的情况）。
    const SNAP_TOLERANCE_PX = 4;
    const measure = (): DOMRect => {
      const raw = target.getBoundingClientRect();
      const outer = target.closest(".dc-mirror-space")?.getBoundingClientRect();
      if (!outer || outer.width <= 0 || outer.height <= 0) return raw;
      const snapX =
        Math.max(raw.left - outer.left, outer.right - raw.right) <= SNAP_TOLERANCE_PX;
      const snapY =
        Math.max(raw.top - outer.top, outer.bottom - raw.bottom) <= SNAP_TOLERANCE_PX;
      if (!snapX && !snapY) return raw;
      return new DOMRect(
        snapX ? outer.left : raw.left,
        snapY ? outer.top : raw.top,
        snapX ? outer.width : raw.width,
        snapY ? outer.height : raw.height
      );
    };
    const applyHole = (rect: DOMRect) => {
      if (document.body.classList.contains("dc-composition-video")) {
        updateVideoHole(rect);
      }
    };
    // 取整一律向外扩（floor 左/上、ceil 右/下）：就近取整会让透明洞在某些边上
    // 少覆盖 0.5px，露出的就是那一条黑缝，具体出现在哪一侧取决于亚像素位置，
    // 左右两侧与上下一样会中招。洞与视频表面共用同一份整数矩形，两者严丝合缝。
    const covered = (rect: DOMRect): DOMRect => {
      const left = Math.floor(rect.left);
      const top = Math.floor(rect.top);
      return new DOMRect(
        left,
        top,
        Math.ceil(rect.left + rect.width) - left,
        Math.ceil(rect.top + rect.height) - top
      );
    };
    const sync = () => {
      raf = 0;
      const rect = covered(measure());
      if (rect.width <= 0 || rect.height <= 0) return;
      applyHole(rect);
      const x = dprScale(rect.left);
      const y = dprScale(rect.top);
      const width = dprScale(rect.width);
      const height = dprScale(rect.height);
      const key = `${x},${y},${width},${height}`;
      // 位置未变不打扰后端，避免高频 ResizeBuffers。
      if (key === surfaceKeyRef.current) return;
      surfaceKeyRef.current = key;
      void resizeNativeSurface(x, y, width, height);
    };
    const schedule = () => {
      if (!raf) raf = window.requestAnimationFrame(sync);
    };
    // transform 过渡（放大/缩小）和整页 zoom 变化不会触发 ResizeObserver，
    // 只同步一次会停在动画起点。布局状态变化后逐帧跟随，直到连续稳定
    // 若干帧或超过 600ms。
    let settleRaf = 0;
    const settle = () => {
      const deadline = performance.now() + 600;
      let stableFrames = 0;
      let previous = "";
      const tick = () => {
        settleRaf = 0;
        const rect = measure();
        const key = `${rect.left.toFixed(1)},${rect.top.toFixed(1)},${rect.width.toFixed(1)},${rect.height.toFixed(1)}`;
        stableFrames = key === previous ? stableFrames + 1 : 0;
        previous = key;
        sync();
        if (stableFrames < 3 && performance.now() < deadline) {
          settleRaf = window.requestAnimationFrame(tick);
        }
      };
      if (settleRaf) window.cancelAnimationFrame(settleRaf);
      settleRaf = window.requestAnimationFrame(tick);
    };
    // 布局状态变化时绘制前先对齐透明洞；后端视频位置随后异步跟随。
    applyHole(measure());
    schedule();
    settle();
    const observer = new ResizeObserver(schedule);
    observer.observe(target);
    // 舞台容器尺寸变化（贴合模式的矩形来源）也必须触发同步。
    const stage = target.closest(".dc-mirror-space");
    if (stage) observer.observe(stage);
    const phone = target.closest(".dc-phone");
    phone?.addEventListener("transitionend", settle);
    window.addEventListener("resize", schedule);
    // 捕获阶段监听任意容器的 scroll（页面内滚动容器不止 window）。
    window.addEventListener("scroll", schedule, true);
    // 低频轮询兜底：拖动设备列表/Inspector 分隔条这类"只平移、不改尺寸"的布局
    // 变化不会触发 ResizeObserver，也没有对应的状态依赖，原生表面与挖洞会停在
    // 旧位置（重影）。100ms 读一次矩形，经 surfaceKeyRef 去重，未变时零开销。
    const poll = window.setInterval(schedule, 100);
    // 鼠标按住期间（分隔条拖拽等）升级为逐帧跟随，拖到哪贴到哪；松手即停。
    let dragging = false;
    let dragRaf = 0;
    const dragTick = () => {
      dragRaf = 0;
      if (!dragging) return;
      sync();
      dragRaf = window.requestAnimationFrame(dragTick);
    };
    const onPointerDown = () => {
      if (dragging) return;
      dragging = true;
      if (!dragRaf) dragRaf = window.requestAnimationFrame(dragTick);
    };
    const onPointerUp = () => {
      dragging = false;
      schedule(); // 松手后补一次终态同步
    };
    window.addEventListener("mousedown", onPointerDown);
    window.addEventListener("mouseup", onPointerUp);
    return () => {
      if (raf) window.cancelAnimationFrame(raf);
      if (settleRaf) window.cancelAnimationFrame(settleRaf);
      if (dragRaf) window.cancelAnimationFrame(dragRaf);
      observer.disconnect();
      phone?.removeEventListener("transitionend", settle);
      window.removeEventListener("resize", schedule);
      window.removeEventListener("scroll", schedule, true);
      window.removeEventListener("mousedown", onPointerDown);
      window.removeEventListener("mouseup", onPointerUp);
      window.clearInterval(poll);
    };
  // sideHidden/inspectorHidden/scale 必须进依赖：左右栏显隐、整页缩放
  // 可能只改变画面位置、不改变尺寸，ResizeObserver 不会触发，视频与透明洞
  // 会留在旧位置。videoSession 也要进：native-video-opened 后 frameAspect 才
  // 应用、框宽高比随之变化，需重新 schedule+settle 用稳定后的矩形，否则开启
  // 投屏瞬间视频矩形偏窄、左右露白（手动缩放窗口才被修正）。
  }, [embedded, state.zoom, state.rotated, state.sideHidden, state.inspectorHidden, state.scale, videoSession, videoOnly]);

  // 视频真实分辨率到达（native-video-opened → frameAspect 应用）后手机框宽高比
  // 才最终确定；而启动期布局（宽高比应用、窗口适配、侧栏动画）可能超出布局
  // effect 单次 settle 的 600ms 窗口，表面矩形会停留在偏窄的旧值、两侧露白。
  // 这里在若干延迟点强制重同步（与布局 effect 共用 surfaceKeyRef 去重，矩形
  // 未变时不会打扰后端），保证最终一定收敛到稳定布局的矩形。
  useEffect(() => {
    if (!embedded || !USE_NATIVE_RENDERER || !videoSession) return;
    const forceSync = () => {
      const target = screenRef.current;
      if (!target) return;
      const rect = target.getBoundingClientRect();
      if (rect.width <= 0 || rect.height <= 0) return;
      if (document.body.classList.contains("dc-composition-video")) updateVideoHole(rect);
      const x = dprScale(rect.left);
      const y = dprScale(rect.top);
      const width = dprScale(rect.width);
      const height = dprScale(rect.height);
      const key = `${x},${y},${width},${height}`;
      if (key === surfaceKeyRef.current) return;
      surfaceKeyRef.current = key;
      void resizeNativeSurface(x, y, width, height);
    };
    const timers = [50, 200, 500, 1000, 1800].map(ms => window.setTimeout(forceSync, ms));
    return () => timers.forEach(timer => window.clearTimeout(timer));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [embedded, videoSession]);

  // 在允许启动投屏前完成注册，避免启动命令返回前的首帧或错误丢失。
  useEffect(() => {
    if (liveMirrorSupported === false) return;
    const scope = Symbol("mirror listeners");
    const cleanups: (() => void)[] = [];
    let disposed = false;
    const subscribe = async <T extends MirrorRequestEvent>(name: string, handle: (event: T) => void) => {
      const unlisten = await listen<T>(name, ({ payload }) => {
        if (!disposed && acceptsMirrorEvent(activeRequestRef.current, payload)) handle(payload);
      });
      if (disposed) unlisten();
      else cleanups.push(unlisten);
    };
    const disposeListeners = () => {
      disposed = true;
      cleanups.splice(0).forEach(unlisten => unlisten());
    };
    const recordLocalInteraction = (event: Event) => {
      if (event.target !== screenRef.current) lastLocalInteractionAtRef.current = Date.now();
    };
    document.addEventListener("pointerdown", recordLocalInteraction, true);
    document.addEventListener("focusin", recordLocalInteraction, true);
    void Promise.all([
      subscribe<MirrorRequestEvent & { message: string }>("native-video-error", ({ requestId, message }) => {
        onStreamFailed(requestId, message);
      }),
      subscribe("native-video-first-frame", ({ requestId }) => {
        onFirstVideoFrame(requestId);
        if (!pendingHoleRef.current) return;
        updateVideoHole(pendingHoleRef.current);
        pendingHoleRef.current = null;
      }),
      subscribe("native-video-playback-stable", ({ requestId }) => onVideoPlaybackStable(requestId)),
      subscribe<NativeVideoSession>("native-video-opened", (session) => {
        layoutGeneration.current += 1;
        setVideoSession(session);
      }),
      subscribe<NativeVideoStats>("native-video-stats", stats => {
        videoStatsRef.current = stats;
        if (diagnosticsVisibleRef.current) refreshDiagnostics(revision => revision + 1);
      }),
      subscribe<MirrorRequestEvent & { occurredAtMs?: number }>("native-video-focus", ({ occurredAtMs }) => {
        const stage = screenRef.current;
        const focused = document.activeElement;
        if (stage && document.hasFocus() && shouldFocusMirrorFromPopup(
          occurredAtMs,
          lastLocalInteractionAtRef.current,
          focused !== null && focused !== document.body && focused !== stage
        )) stage.focus({ preventScroll: true });
      }),
      subscribe<MirrorRequestEvent & { text: string }>("device-clipboard-changed", ({ text }) => {
        void navigator.clipboard?.writeText(text).catch(() => {
          feedback("设备已复制 · 电脑剪贴板写入失败");
        });
      })
    ]).then(() => {
      if (!disposed) {
        listenerScopeRef.current = scope;
        setNativeListenersReady(true);
      }
    }, () => {
      if (disposed) return;
      disposeListeners();
      setListenerFailed(true);
      feedback("无法订阅桌面投屏事件 · 点击启动投屏重试");
    });
    return () => {
      disposeListeners();
      document.removeEventListener("pointerdown", recordLocalInteraction, true);
      document.removeEventListener("focusin", recordLocalInteraction, true);
      if (listenerScopeRef.current === scope) listenerScopeRef.current = null;
      window.clearTimeout(reconnectRef.current.timer);
      if (activeRequestRef.current !== null) void stopTransport();
      else detachVideoRef.current?.();
    };
  }, [listenerAttempt, liveMirrorSupported === false]);

  // 把真实视频宽高比上报全局状态：精简模式的窗口适配（fitWindowForMode）优先用它，
  // 而非设备物理分辨率——scrcpy 裁掉导航栏等后两者不一致，窗口宽度按物理分辨率
  // 计算会使舞台高于画面所需，上下留出黑边。
  useEffect(() => {
    dispatch({
      type: "video-aspect",
      value: videoSession ? videoSession.width / videoSession.height : null
    });
  }, [videoSession, dispatch]);

  // 投屏中手机框宽高比跟随真实视频（设备旋转后自动横屏），避免横屏画面被竖框拉伸。
  const videoLandscape = !!videoSession && videoSession.width > videoSession.height;
  const landscape = embedded ? videoLandscape : state.rotated;
  // 投影区宽高比写入 CSS 变量 --dc-ar：投屏中取视频真实分辨率，未投屏用默认
  // 竖/横屏比例。样式按容器尺寸等比适配（超出方向留边），画面永不拉伸。
  const videoAspect = embedded && videoSession
    ? videoSession.width / videoSession.height
    : landscape ? 19.3 / 9 : 9 / 19.3;
  // 精简模式：投屏占主体，设备操作移到右侧竖排操作栏（复用下方同一批控制函数）。
  const compact = state.viewMode === "compact";
  const videoStats = videoStatsRef.current;
  const diag = diagRef.current;

  const pill = (icon: IconName, label: string, action: () => void, className = "", disabled = false) => (
    <button type="button" className={className} aria-label={label}
      title={disabled ? `${label} · 当前不可用` : label} onClick={action} disabled={disabled}>
      <Icon name={icon} />
    </button>
  );
  const textButton = (label: string, className = "") => (
    <button type="button" className={className} aria-label={label} title={label}
      aria-expanded={textInputOpen} disabled={!workspaceControlReady}
      onClick={event => {
        if (textInputOpen) closeText();
        else {
          textOpener.current = event.currentTarget;
          setTextInputOpen(true);
        }
      }}><Icon name="keyboard" /></button>
  );
  const mediaResults = Object.values(mediaFeedback)
    .filter((result): result is MediaFeedback => !!result && result.serial === serial).map(currentMedia => (
    <div key={currentMedia.kind} className="dc-media-result" data-mirror-media-result={currentMedia.kind}>
      <span role="status" title={currentMedia.message}>
        <span className="dc-media-short" aria-hidden="true">
          {currentMedia.kind === "screenshot" ? "截图" : "录制"}<br />{currentMedia.short}
        </span>
        <span className="dc-media-message">{currentMedia.message}</span>
      </span>
      {currentMedia.path && (
        <div className="dc-media-actions">
          {currentMedia.retryCopy && pill("recent", "重试复制截图", () => void actOnMedia("copy", currentMedia), "", mediaActionBusy)}
          {pill("play", currentMedia.kind === "screenshot" ? "打开图片" : "打开录制文件",
            () => void actOnMedia("open", currentMedia), "", mediaActionBusy)}
          {pill("sidebar", currentMedia.kind === "screenshot" ? "定位截图文件" : "定位录制文件",
            () => void actOnMedia("reveal", currentMedia), "", mediaActionBusy)}
        </div>
      )}
      {compact && state.compactRailHidden && !(currentMedia.kind === "screenshot" ? captureBusy : recordingBusy)
        && <button type="button" aria-label={currentMedia.kind === "screenshot" ? "关闭截图提示" : "关闭录制提示"}
          onClick={() => setMediaFeedback(previous => ({ ...previous, [currentMedia.kind]: undefined }))}>×</button>}
    </div>
  ));

  return (
    <main className={compact ? "dc-center dc-compact-mode" : "dc-center"}>
      {!compact && (
        <header className="dc-center-head">
          <div className="dc-head-device">
            <h2>{headerTitle}</h2>
            <small>{headerSubtitle}</small>
          </div>
          <div className="dc-head-actions">
            {onToggleDiagnostics && (
              <button type="button" className="dc-round" aria-label="投屏诊断" title="投屏诊断"
                aria-pressed={!!diagnosticsOpen} onClick={onToggleDiagnostics}><Icon name="diagnostic" /></button>
            )}
            <button type="button" className="dc-round" aria-label="显示或隐藏设备列表" title="设备列表" onClick={() => dispatch({ type: "toggle-side" })}><Icon name="sidebar" /></button>
            <button type="button" className="dc-round" aria-label="显示或隐藏 Inspector" title="Inspector" onClick={() => dispatch({ type: "toggle-inspector" })}><Icon name="inspector" /></button>
          </div>
        </header>
      )}

      <div className="dc-mirror-column">
        <div className="dc-mirror-space">
          <div
            className={landscape ? "dc-phone landscape" : "dc-phone"}
            style={{
              transform: videoOnly ? "none" : `scale(${state.zoom})`,
              "--dc-ar": `${videoAspect}`
            } as CSSProperties}
            aria-label="设备投屏画面"
          >
            <div
              className="dc-screen"
              ref={screenRef}
              tabIndex={embedded ? 0 : -1}
              aria-label="投屏画面，聚焦后可用键盘操作设备"
              onKeyDown={onMirrorKeyDown}
              onBlur={(event) => {
                if (!event.currentTarget.contains(event.relatedTarget)) releaseMirrorInputs();
              }}
            >
              <canvas
                ref={canvasRef}
                width={1080}
                height={2340}
                style={{
                  display: embedded ? "block" : "none",
                  visibility: frameReady ? "visible" : "hidden",
                  position: "absolute",
                  inset: 0,
                  width: "100%",
                  height: "100%",
                  zIndex: 8,
                  background: "#000",
                  pointerEvents: embedded ? "auto" : "none",
                  touchAction: "none"
                }}
                onPointerDown={startTouch}
                onPointerMove={moveTouch}
                onPointerUp={finishTouch}
                onPointerCancel={(event) => finishTouch(event, true)}
                onLostPointerCapture={(event) => finishTouch(event, true)}
                onWheel={sendWheel}
                // 对齐 scrcpy：右键=返回键，中键=主页键。
                onAuxClick={(event) => {
                  if (event.button !== 1 || !pointerInputRequest()) return;
                  event.preventDefault();
                  void tapKey(3, "主页键");
                }}
                onContextMenu={(event) => {
                  if (!pointerInputRequest()) return;
                  event.preventDefault();
                  void tapKey(4, "返回键");
                }}
              />
              {!videoOnly && !(embedded && frameReady) && (
                <div className="dc-screen-empty">
                  <span className="dc-screen-empty-icon" aria-hidden="true">
                    <Icon name="phone" size={38} />
                  </span>
                  <strong>{liveMirrorSupported === false ? "当前平台未接入实时投屏" : embedded
                    ? "等待投屏画面" : serial ? "未投屏" : "未连接设备"}</strong>
                  <span className="dc-screen-empty-hint">
                    {workspaceError && (workspacePhase === "failed" || workspacePhase === "retrying")
                      ? workspaceError
                      : liveMirrorSupported === false ? "可使用依赖本机 ADB 的 Android 设备工具" : serial
                      ? embedded ? "设备已选中，正在建立视频流…" : manualStopRef.current === serial
                        ? `点击下方播放按钮，把「${headerTitle}」投屏到此处`
                        : `正在把「${headerTitle}」自动投屏到此处…`
                      : "连接 USB 真机或启动模拟器后即可投屏"}
                  </span>
                  {workspacePhase === "failed" && (
                    <button type="button" className="dc-small-button primary" onClick={embedRealDevice}>重新连接</button>
                  )}
                </div>
              )}
            </div>
          </div>

          <div className="dc-zoom">
            {pill(embedded ? "stop" : "play", embedded ? "停止投屏" : "启动实机投屏", embedded ? () => void stopRealDevice(true) : embedRealDevice, "dc-zoom-button")}
            {textButton("注入文本", "dc-zoom-button")}
            {pill("zoomIn", "放大", () => dispatch({ type: "zoom", value: "in" }), "dc-zoom-button")}
            {pill("maximize", "适应屏幕", () => dispatch({ type: "zoom", value: "fit" }), "dc-zoom-button")}
            {pill("zoomOut", "缩小", () => dispatch({ type: "zoom", value: "out" }), "dc-zoom-button")}
          </div>

        </div>
        {/* Native video can mask or overpaint everything inside the stage.
            Receipts and other controls belong in unmasked desktop chrome. */}
        {(textInputOpen || diagnosticsOpen && (videoStats || diag)
          || compact && state.compactRailHidden && mediaResults.length > 0) && (
          <div className="dc-mirror-accessories" hidden={videoOnly}>
            {diagnosticsOpen && (videoStats || diag) && (
              <div className="dc-mirror-diagnostics" data-mirror-diagnostics>
                {videoStats && (
                  <>
                    {videoStats.width}×{videoStats.height} · 主机重同步 {videoStats.hostQueueResyncs ?? videoStats.queueFull}
                    <br />
                    p95 · 主机排队 {(videoStats.hostVideoQueueP95Ms ?? 0).toFixed(1)}ms
                    {" · "}控制排队 {(videoStats.controlQueueP95Ms ?? 0).toFixed(1)}ms
                    {" / 写任务 "}{(videoStats.controlJobP95Ms ?? 0).toFixed(1)}ms
                    <br />
                  </>
                )}
                {diag ? (
                  <>
                    Web 解 {diag.fps.toFixed(1)} fps · 解码 p95 {diag.webDecodeP95Ms.toFixed(1)}ms
                    {" · "}收包到绘制 p95 {diag.webPacketToDrawP95Ms.toFixed(1)}ms
                    <br />队列峰 {diag.queuePeak} · 重同步 {diag.queueResets} · 投递均 {diag.rustEmitAvgMs.toFixed(2)}ms
                  </>
                ) : videoStats && (
                  <>
                    {videoStats.decoderPath === "gpu-d3d11" && "原生 D3D11 解码 · "}
                    {videoStats.decoderPath === "cpu-nv12" && "原生 NV12 上传 · "}
                    帧距 p95 {videoStats.renderFrameIntervalP95Ms.toFixed(1)}ms
                    {" · "}解码 {(videoStats.nativeDecodeWorkP95Ms ?? 0).toFixed(1)}ms
                    {" · "}提交呈现 {(videoStats.nativePresentWorkP95Ms ?? 0).toFixed(1)}ms
                  </>
                )}
              </div>
            )}
            {textInputOpen && (
              <div className="dc-text-entry" role="group" aria-label="输入到设备"
                onKeyDown={event => {
                  if (event.key === "Escape" && !event.nativeEvent.isComposing && event.nativeEvent.keyCode !== 229) {
                    event.stopPropagation();
                    closeText();
                  }
                }}>
                <input
                  aria-label="注入到真机的文本"
                  value={textInput}
                  autoFocus
                  onChange={(event) => setTextInput(event.target.value)}
                  onKeyDown={(event) => {
                    if (event.key === "Enter" && !event.nativeEvent.isComposing && event.nativeEvent.keyCode !== 229) {
                      event.preventDefault();
                      void submitText();
                    }
                  }}
                />
                <button type="button" className="dc-small-button primary" disabled={!workspaceControlReady}
                  onClick={() => void submitText()}>注入</button>
                <button type="button" className="dc-small-button" onClick={closeText}>关闭</button>
              </div>
            )}
            {compact && state.compactRailHidden && mediaResults.length > 0 && (
              <div className="dc-compact-media-notice" aria-label="媒体结果">{mediaResults}</div>
            )}
          </div>
        )}
      </div>

      {compact && !state.compactRailHidden && (
        <aside className="dc-compact-rail" aria-label="设备操作" hidden={videoOnly}
          onKeyDown={event => { if (event.key === "Escape" && railMore) {
            event.stopPropagation();
            setRailMore(false);
            event.currentTarget.querySelector<HTMLButtonElement>("[data-rail-more]")?.focus();
          } }}>
          {pill(embedded ? "stop" : "play", embedded ? "停止投屏" : "启动投屏", embedded ? () => void stopRealDevice(true) : embedRealDevice,
            workspacePhase === "ready" ? "dc-rail-connected" : "")}
          <span className="dc-rail-sep" aria-hidden="true" />
          {pill("back", "返回键", () => void tapKey(4, "返回键"), "", !workspaceControlReady)}
          {pill("home", "主页键", () => void tapKey(3, "主页键"), "", !workspaceControlReady)}
          {pill("recent", "最近任务", () => void tapKey(187, "最近任务键"), "", !workspaceControlReady)}
          <span className="dc-rail-sep" aria-hidden="true" />
          <button type="button" aria-label="截图" aria-keyshortcuts="Control+Shift+S"
            title="保存并复制原图（Ctrl+Shift+S）· F10 进入纯画面"
            disabled={!streamMatches || !embedded || captureBusy} onClick={() => void handleCapture()}>
            <Icon name="camera" />
          </button>
          {pill("record", recordingLabel, () => void handleRecord(),
            recordingBusy ? "recording" : "", !streamMatches || !embedded || recordingBusy)}
          {textButton("输入文字")}
          <button type="button" data-rail-more aria-expanded={railMore} aria-label="更多设备操作"
            title="更多设备操作" onClick={() => setRailMore(open => !open)}>···</button>
          {railMore && <div className="dc-rail-extra" aria-label="更多设备操作">
          {pill("rotate", "旋转设备", () => void runDeviceAction("旋转", rotateDevice), "", !workspaceControlReady)}
          {pill("power", "按设备电源键", () => void tapKey(26, "电源键", () => setScreenOn(on => !on)), "", !workspaceControlReady)}
          {pill("bell", "通知栏", () => void runDeviceAction("通知栏", (requestId) => expandPanel(requestId, "notification")), "", !workspaceControlReady)}
          {pill(
            screenOn ? "moon" : "sun",
            screenOn ? "仅关闭设备屏幕" : "开启设备屏幕",
            () =>
              void runDeviceAction(screenOn ? "息屏" : "亮屏", async (requestId) => {
                const next = !screenOn;
                const ok = await setScreenPower(requestId, next);
                if (ok && stillTargetsMirror(requestId)) setScreenOn(next);
                return ok;
              }),
            "", !workspaceControlReady
          )}
          {pill("volumeUp", "音量+", () => void tapKey(24, "音量+"), "", !workspaceControlReady)}
          {pill("volumeDown", "音量-", () => void tapKey(25, "音量-"), "", !workspaceControlReady)}
          {onToggleDiagnostics && pill("diagnostic", diagnosticsOpen ? "关闭投屏诊断" : "打开投屏诊断", onToggleDiagnostics)}
          </div>}
          <span className="dc-rail-sep" aria-hidden="true" />
          {pill("chevronRight", "收起操作栏", () => dispatch({ type: "toggle-compact-rail" }))}
          {mediaResults}
        </aside>
      )}

      {!compact && (
      <footer className="dc-bottom">
        <span className="dc-pill dc-live" role="status">
          <i className={`dc-led${embedded && frameReady ? "" : " muted"}`} aria-hidden="true" />
          <span data-live>{recordingBusy && recordingTarget === serial ? "录制任务" : workspacePhase === "ready" ? "实时"
            : workspacePhase === "retrying" ? "重连中" : workspacePhase === "connecting" ? "连接中"
              : workspacePhase === "failed" ? "未连接" : "未投屏"}</span>
        </span>
        <div className="dc-pill">
          {pill("back", "返回键", () => void tapKey(4, "返回键"))}
          {pill("home", "主页键", () => void tapKey(3, "主页键"))}
          {pill("recent", "最近任务", () => void tapKey(187, "最近任务键"))}
        </div>
        <div className="dc-pill">
          {pill("camera", "截图", () => void handleCapture(), "", captureBusy || !streamMatches || !embedded)}
          {pill("record", recordingLabel, () => void handleRecord(),
            recordingBusy ? "recording" : "", recordingBusy || !streamMatches || !embedded)}
        </div>
        <div className="dc-pill">
          {pill("volumeUp", "音量+", () => void tapKey(24, "音量+"))}
          {pill("volumeDown", "音量-", () => void tapKey(25, "音量-"))}
          {pill("power", "电源键", () => void tapKey(26, "电源键", () => setScreenOn(on => !on)))}
          {pill("bell", "通知栏", () => void runDeviceAction("通知栏", (requestId) => expandPanel(requestId, "notification")))}
          {pill(
            screenOn ? "moon" : "sun",
            screenOn ? "息屏" : "亮屏",
            () =>
              void runDeviceAction(screenOn ? "息屏" : "亮屏", async (requestId) => {
                const next = !screenOn;
                const ok = await setScreenPower(requestId, next);
                if (ok && stillTargetsMirror(requestId)) setScreenOn(next);
                return ok;
              })
          )}
        </div>
        {mediaResults}
        <div className="dc-pill">
          {pill("rotate", "旋转设备", () => void runDeviceAction("旋转", rotateDevice))}
          {pill("mcp", "MCP 配置", () => dispatch({ type: "tab", value: "mcp" }))}
        </div>
      </footer>
      )}
    </main>
  );
}
