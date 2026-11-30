import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type Dispatch,
  type PointerEvent as ReactPointerEvent,
  type WheelEvent as ReactWheelEvent
} from "react";
import { listen } from "@tauri-apps/api/event";
import { type ConsoleAction, type ConsoleState } from "../../consoleState";
import { mapViewportPoint } from "./viewport";
import {
  createNativeSurface,
  destroyNativeSurface,
  expandPanel,
  lastNativeError,
  nativeKey,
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
import { captureScreenshot } from "../../hooks/useScreenshot";
import { recordScreen, recordingSupport } from "../../hooks/useRecording";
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

// 物理键盘 → Android keycode（scrcpy 控制协议）。未列出的单字符走 inject text / 剪贴板粘贴。
const ANDROID_KEY_MAP: Record<string, number> = {
  Enter: 66,
  Backspace: 67,
  Delete: 112,
  Escape: 4,
  Tab: 61,
  ArrowUp: 19,
  ArrowDown: 20,
  ArrowLeft: 21,
  ArrowRight: 22,
  Home: 3,
  End: 123
};

interface Props {
  state: ConsoleState;
  dispatch: Dispatch<ConsoleAction>;
}

export function MirrorPanel({ state, dispatch }: Props) {
  const feedback = (value: string) => dispatch({ type: "feedback", value });
  const pushEvent = (name: string, detail: string, time: string) =>
    dispatch({ type: "push-event", value: { name, detail, time } });
  const screenRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  // 布局 generation：视频尺寸或画布变化时递增，用于拒绝针对旧布局计算的点击。
  const layoutGeneration = useRef(0);
  const detachVideoRef = useRef<(() => void) | null>(null);
  // pointermove 可能远超 60Hz，逐事件发 IPC+TCP 会堆积。按帧合并、去重，
  // 只在每帧发最后一个点；UP/DOWN 前冲刷，保证手势顺序完整。
  const movePointRef = useRef<{ x: number; y: number } | null>(null);
  const moveRafRef = useRef(0);
  // 拖动结束时 Android 会用最后几个事件算速度：若最后一个 move 与 UP 紧挨着
  // 发出，快速轻扫会被判成 fling，页面一下子滑到底。抬手前停顿 120ms 并补一个
  // 原地 move，把速度压到 0，滑动多少就停多少。
  const dragStartRef = useRef<{ x: number; y: number } | null>(null);
  const dragMovedRef = useRef(false);
  const touchActiveRef = useRef(false);
  const settlePointRef = useRef<{ x: number; y: number } | null>(null);
  const settleTimerRef = useRef(0);
  // 触控板一个手势会产生几十个 wheel 事件，逐个注入会把页面直接滑到底。
  // 按帧累加 delta，每帧最多注入一次，并限制单次幅度。
  const wheelRef = useRef({ x: 0, y: 0, point: null as { x: number; y: number } | null });
  const wheelRafRef = useRef(0);
  // 合成模式的透明洞要等第一帧呈递后再打开，避免启动瞬间露出桌面。
  const pendingHoleRef = useRef<{ left: number; top: number; width: number; height: number } | null>(null);
  const serialRef = useRef<string | null>(null);
  // 断流自动重连：attempts 计数（流存活 8s 后重置），embedRef 指向最新
  // embedRealDevice，避免事件监听闭包捕获旧渲染的函数。
  const reconnectRef = useRef({ attempts: 0, timer: 0, resetTimer: 0 });
  const embedRef = useRef<() => Promise<void>>(async () => {});
  const [embedded, setEmbedded] = useState(false);
  const [recordingBusy, setRecordingBusy] = useState(false);
  const [videoSession, setVideoSession] = useState<NativeVideoSession | null>(null);
  const [videoStats, setVideoStats] = useState<NativeVideoStats | null>(null);
  const [diag, setDiag] = useState<WebCodecsDiagnostics | null>(null);
  const [textInputOpen, setTextInputOpen] = useState(false);
  const [textInput, setTextInput] = useState("");
  const [screenOn, setScreenOn] = useState(true);
  const [headerInfo, setHeaderInfo] = useState<DeviceInfoView | null>(null);

  // 顶栏跟随真实选中设备：读取型号/系统版本用于展示。
  useEffect(() => {
    const serial = state.selectedSerial;
    setHeaderInfo(null);
    if (!serial) return;
    let cancelled = false;
    readDeviceInfo(serial)
      .then(info => { if (!cancelled) setHeaderInfo(info); })
      .catch(() => { /* 读取失败仅影响顶栏文案 */ });
    return () => { cancelled = true; };
  }, [state.selectedSerial]);

  const serial = state.selectedSerial;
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

  const embedRealDeviceImpl = async () => {
    const canvas = canvasRef.current;
    if (!canvas) {
      feedback("未找到视频画布，无法启动真机视频");
      return;
    }

    // 优先用左侧选中的设备；未选中或选中已离线时回退到首个可用设备。
    let serial = state.selectedSerial;
    const discovered = await listDevices().catch(() => []);
    // 断流自动重连必须回到原来那台设备：投屏期间用户在设备列表里的选择
    // 可能已变化，不能让重连悄悄改投别的设备（serialRef 保留着断流的序列号；
    // 手动停止/切设备时它已被清空，不影响正常选择）。
    const streaming = serialRef.current;
    if (streaming && discovered.some(device => device.serial === streaming && device.usable)) {
      serial = streaming;
    }
    if (serial && !discovered.some(device => device.serial === serial && device.usable)) {
      serial = null;
    }
    if (!serial) {
      const usable = discovered.find(device => device.usable);
      if (!usable) {
        feedback("未发现可用的 ADB 设备 · 请连接并授权真机");
        return;
      }
      serial = usable.serial;
    }
    serialRef.current = serial;

    detachVideoRef.current?.();
    detachVideoRef.current = null;
    setVideoSession(null);
    setVideoStats(null);
    setDiag(null);

    let stream = null;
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
          stream = await startNativeScrcpy(serial, NATIVE_SCRCPY_SERVER);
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
      try {
        detachVideoRef.current = await attachNativeVideo(canvas, {
          onSession: (session) => {
            layoutGeneration.current += 1;
            setVideoSession(session);
          },
          onStats: (stats) => setVideoStats(stats),
          onDiagnostics: (value) => setDiag(value)
        });
      } catch (error) {
        feedback(`WebCodecs 初始化失败 · ${String(error)}`);
        return;
      }
      stream = await startNativeScrcpy(serial, NATIVE_SCRCPY_SERVER);
    }

    if (!stream) {
      detachVideoRef.current?.();
      detachVideoRef.current = null;
      feedback("H.264 视频流启动失败 · 请检查 ADB 与 scrcpy server");
      return;
    }
    setEmbedded(true);
    pushEvent("start_mirror", `${serial} · ${renderer}`, "实时");
    feedback(`${renderer}真机视频已启动 · ${stream.scid} · 主机端口 ${stream.port} · 键盘/鼠标可直接操作`);
    // 流存活 8 秒视为稳定，重置自动重连计数；若 8 秒内再次断开则消耗重连额度。
    window.clearTimeout(reconnectRef.current.resetTimer);
    reconnectRef.current.resetTimer = window.setTimeout(() => {
      reconnectRef.current.attempts = 0;
    }, 8000);
  };
  // 并发护栏：用户连点、F9、自动重连与切设备 effect 撞车时，重叠的 embed
  // 会销毁重建覆盖层与流（建窗+D3D11 初始化是重操作），直接丢弃后来者。
  const embeddingRef = useRef(false);
  const embedRealDevice = async () => {
    if (embeddingRef.current) return;
    embeddingRef.current = true;
    try {
      await embedRealDeviceImpl();
    } finally {
      embeddingRef.current = false;
    }
  };
  embedRef.current = embedRealDevice;

  const stopRealDevice = async () => {
    if (moveRafRef.current) {
      window.cancelAnimationFrame(moveRafRef.current);
      moveRafRef.current = 0;
    }
    movePointRef.current = null;
    if (wheelRafRef.current) {
      window.cancelAnimationFrame(wheelRafRef.current);
      wheelRafRef.current = 0;
    }
    wheelRef.current = { x: 0, y: 0, point: null };
    if (settleTimerRef.current) {
      window.clearTimeout(settleTimerRef.current);
      settleTimerRef.current = 0;
    }
    dragStartRef.current = null;
    dragMovedRef.current = false;
    settlePointRef.current = null;
    touchActiveRef.current = false;
    detachVideoRef.current?.();
    detachVideoRef.current = null;
    updateVideoHole(null);
    const streamStopped = await stopNativeScrcpy();
    // 返回 false 只表示当前没有原生 surface（WebCodecs 模式恒为如此），不是失败。
    await destroyNativeSurface();
    pushEvent("stop_mirror", serialRef.current ?? "已断开", "实时");
    setEmbedded(false);
    serialRef.current = null;
    setVideoSession(null);
    setVideoStats(null);
    setDiag(null);
    feedback(streamStopped ? "投屏已停止" : "投屏已停止 · 视频流此前已断开");
  };

  // 投屏中切换左侧设备 → 自动把镜像切到新设备（停旧流、起新流）。
  const switchingRef = useRef(false);
  useEffect(() => {
    const target = state.selectedSerial;
    if (!embedded || !target || target === serialRef.current || switchingRef.current) return;
    switchingRef.current = true;
    void (async () => {
      try {
        // 目标必须真实可用才切换：选中项可能只是历史残留（设备已离线），而当前
        // 流走的是"首个可用设备"回退——此时切换会在 embed 里再次回退到同一台，
        // serial 永不等于 target，形成停流→重投→再停的死循环（每秒重建流，
        // 界面卡死）。目标不可用就保持现状，等用户真的选了一台可用设备。
        const discovered = await listDevices().catch(() => []);
        if (!discovered.some(device => device.serial === target && device.usable)) return;
        feedback(`正在切换到设备 ${target} …`);
        await stopRealDevice();
        await embedRealDevice();
      } finally {
        switchingRef.current = false;
      }
    })();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [state.selectedSerial, embedded]);

  // clampOutside：move/up 时指针可能已拖出画面（含黑边），把点夹回视频区域边缘，
  // 保证手势收尾的 UP 一定送达设备，避免"滑出一半卡死"。down 仍要求点必须在画面内。
  const nativePoint = (
    event: { currentTarget: HTMLCanvasElement; clientX: number; clientY: number },
    clampOutside = false
  ) => {
    const width = videoSession?.width ?? videoStats?.width ?? 1080;
    const height = videoSession?.height ?? videoStats?.height ?? 2340;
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
    if (!serialRef.current) {
      feedback("截图需要已连接真实设备 · 请先投屏");
      return;
    }
    feedback("正在截取原分辨率画面…");
    try {
      const shot = await captureScreenshot(serialRef.current);
      pushEvent("take_screenshot", `${shot.width}×${shot.height} · 已保存`, "刚完成");
      feedback(`截图已保存 · ${shot.width}×${shot.height} · ${shot.path}`);
    } catch (error) {
      feedback(`截图失败 · ${String(error)}`);
    }
  };

  const handleRecord = async () => {
    if (!serialRef.current) {
      feedback("录制需要已连接真实设备 · 请先投屏");
      return;
    }
    if (recordingBusy) return;
    let supported = false;
    try {
      supported = await recordingSupport(serialRef.current);
    } catch (error) {
      feedback(`录制能力探测失败 · ${String(error)} · 请检查设备连接后重试`);
      return;
    }
    if (!supported) {
      feedback("当前设备既无 screenrecord 也无内置 scrcpy · 录制不可用");
      return;
    }
    dispatch({ type: "record" });
    try {
      setRecordingBusy(true);
      feedback("正在录制 10 秒…（录制期间请勿断开设备）");
      const result = await recordScreen(serialRef.current, 10);
      const segmentNote = result.segments.length > 1 ? ` · ${result.segments.length} 段（方向变化分段）` : "";
      const probe = result.segments[0]?.probe;
      const qcNote = probe
        ? ` · ${probe.codec} ${probe.width}x${probe.height} ${(probe.durationMs / 1000).toFixed(1)}s ${(probe.frames / (probe.durationMs / 1000)).toFixed(0)}fps`
        : " · 品控解析失败";
      pushEvent("record_screen", `${result.seconds}s · ${result.channel} · ${Math.round(result.bytes / 1024)}KB`, "刚完成");
      feedback(`录制已保存[${result.channel}]${qcNote} · ${Math.round(result.bytes / 1024)}KB${segmentNote} · ${result.path}`);
    } catch (error) {
      feedback(`录制失败 · ${String(error)}`);
    } finally {
      setRecordingBusy(false);
      dispatch({ type: "record" });
    }
  };

  const injectPoint = async (action: "down" | "move" | "up", point: { x: number; y: number }) => {
    if (!embedded) return;
    const ok = await nativeTouch(action, point.x, point.y, 0);
    if (!ok) {
      // 控制通道已断/未连接时继续点击毫无意义：复位到未投屏态，提示重新投屏。
      if (/control|not connected|write/i.test(lastNativeError)) {
        detachVideoRef.current?.();
        detachVideoRef.current = null;
        void stopNativeScrcpy();
        setEmbedded(false);
        setVideoSession(null);
        setVideoStats(null);
        setDiag(null);
        feedback(`投屏控制通道已断开 · ${lastNativeError} · 请重新启动投屏`);
      } else {
        feedback(`设备触摸注入失败 · ${lastNativeError}`);
      }
    }
  };

  const sendTouch = async (action: "down" | "move" | "up", event: ReactPointerEvent<HTMLCanvasElement>) => {
    event.preventDefault();
    // down 必须在画面内才开始；move/up 允许夹取到边缘，确保手势完整收尾。
    const point = nativePoint(event, action !== "down");
    if (point) await injectPoint(action, point);
  };

  const flushMove = () => {
    if (moveRafRef.current) {
      window.cancelAnimationFrame(moveRafRef.current);
      moveRafRef.current = 0;
    }
    const point = movePointRef.current;
    movePointRef.current = null;
    if (point) void injectPoint("move", point);
  };

  const queueMove = (event: ReactPointerEvent<HTMLCanvasElement>) => {
    event.preventDefault();
    const point = nativePoint(event, true);
    if (!point) return;
    // 只保留最新点：同一帧内多次 pointermove 只发一次，避免 IPC/TCP 队列堆积。
    const start = dragStartRef.current;
    if (start && Math.hypot(point.x - start.x, point.y - start.y) > 4) {
      dragMovedRef.current = true;
    }
    movePointRef.current = point;
    if (!moveRafRef.current) {
      moveRafRef.current = window.requestAnimationFrame(() => {
        moveRafRef.current = 0;
        const pending = movePointRef.current;
        movePointRef.current = null;
        if (pending) void injectPoint("move", pending);
      });
    }
  };

  // 抬手：拖动过则先停顿并补一个原地 move，抑制 Android fling；纯点击立即 UP。
  const finishTouch = (event: ReactPointerEvent<HTMLCanvasElement>) => {
    if (!touchActiveRef.current) return;
    touchActiveRef.current = false;
    const point = nativePoint(event, true);
    flushMove();
    const moved = dragMovedRef.current;
    dragStartRef.current = null;
    dragMovedRef.current = false;
    if (moved && point) {
      settlePointRef.current = point;
      settleTimerRef.current = window.setTimeout(() => {
        settleTimerRef.current = 0;
        const settled = settlePointRef.current;
        settlePointRef.current = null;
        if (!settled) return;
        // 必须串行：UP 先于原地 MOVE 到达会让速度计算仍然看到旧轨迹。
        void injectPoint("move", settled).then(() => injectPoint("up", settled));
      }, 120);
    } else {
      void sendTouch("up", event);
    }
  };

  // 滚轮按帧合并：deltaMode 归一化到像素，每帧最多一次注入，单次封顶 100px
  // （恰好一个标准滚轮档），避免触控板连续事件让页面瞬间滑到底。
  const queueWheel = (event: ReactWheelEvent<HTMLCanvasElement>) => {
    if (!embedded) return;
    event.preventDefault();
    const point = nativePoint(event);
    if (!point) return;
    const unit = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? 600 : 1;
    wheelRef.current.x += event.deltaX * unit;
    wheelRef.current.y += event.deltaY * unit;
    wheelRef.current.point = point;
    if (wheelRafRef.current) return;
    wheelRafRef.current = window.requestAnimationFrame(() => {
      wheelRafRef.current = 0;
      const { x, y, point: target } = wheelRef.current;
      wheelRef.current = { x: 0, y: 0, point: null };
      if (!target || (x === 0 && y === 0)) return;
      // 向下滚 deltaY>0 → 内容下移取负，与原逐事件实现保持一致。
      const clamp = (value: number) => Math.max(-100, Math.min(100, -value)) / 100 * 65536;
      void nativeScroll(target.x, target.y, clamp(x), clamp(y));
    });
  };

  const tapKey = async (keycode: number, label: string, onOk?: () => void) => {
    if (!embedded) {
      feedback("请先启动真机视频");
      return;
    }
    const down = await nativeKey("down", keycode);
    const up = await nativeKey("up", keycode);
    if (down && up) onOk?.();
    feedback(down && up ? `${label} 已注入` : `${label} 注入失败`);
  };

  // 真实设备控制操作（需投屏中）：统一做 embedded 校验与结果反馈。
  const runDeviceAction = async (label: string, fn: () => Promise<boolean>) => {
    if (!embedded) {
      feedback("请先启动真机视频");
      return;
    }
    const ok = await fn();
    feedback(ok ? `${label}已执行` : `${label}失败`);
  };

  const submitText = async () => {
    if (!embedded) {
      feedback("请先启动真机视频");
      return;
    }
    const value = textInput.trim();
    if (!value) {
      feedback("请输入要注入的文本");
      return;
    }
    const ok = await nativeText(value);
    feedback(ok ? `文本已注入 · ${value}` : "文本注入失败");
    if (ok) {
      setTextInput("");
      setTextInputOpen(false);
    }
  };

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "F9" || embedded) return;
      event.preventDefault();
      void embedRealDevice();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  });

  // 投屏后键盘直接操作真机：功能键映射为 Android keycode，可打印字符（含中文）走文本/剪贴板注入。
  useEffect(() => {
    if (!embedded) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (textInputOpen || event.isComposing) return;
      // Ctrl+V：把电脑剪贴板文本粘贴到手机（走 scrcpy set_clipboard+paste / inject_text）
      if ((event.ctrlKey || event.metaKey) && (event.key === "v" || event.key === "V")) {
        event.preventDefault();
        void navigator.clipboard
          .readText()
          .then((text) => {
            if (text) void nativeText(text);
            else feedback("系统剪贴板为空");
          })
          .catch(() => feedback("无法读取系统剪贴板 · 请用注入文本框"));
        return;
      }
      if (event.ctrlKey || event.metaKey || event.altKey) return;
      const keycode = ANDROID_KEY_MAP[event.key];
      if (keycode !== undefined) {
        event.preventDefault();
        void nativeKey("down", keycode).then((down) => {
          if (down) void nativeKey("up", keycode);
        });
        return;
      }
      if (event.key.length === 1) {
        event.preventDefault();
        void nativeText(event.key);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [embedded, textInputOpen]);

  useEffect(() => {
    const releaseInputs = () => {
      if (!embedded) return;
      void nativeReleaseInputs().then((count) => {
        if (count > 0) feedback("输入已释放 · 视频继续");
      });
    };
    const onVisibilityChange = () => {
      if (document.hidden) releaseInputs();
    };
    window.addEventListener("blur", releaseInputs);
    document.addEventListener("visibilitychange", onVisibilityChange);
    return () => {
      window.removeEventListener("blur", releaseInputs);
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
    let lastKey = "";
    const applyHole = (rect: DOMRect) => {
      if (document.body.classList.contains("dc-composition-video")) {
        updateVideoHole(rect);
      }
    };
    const sync = () => {
      raf = 0;
      const rect = target.getBoundingClientRect();
      if (rect.width <= 0 || rect.height <= 0) return;
      applyHole(rect);
      const x = dprScale(rect.left);
      const y = dprScale(rect.top);
      const width = dprScale(rect.width);
      const height = dprScale(rect.height);
      const key = `${x},${y},${width},${height}`;
      // 位置未变不打扰后端，避免高频 ResizeBuffers。
      if (key === lastKey) return;
      lastKey = key;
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
        const rect = target.getBoundingClientRect();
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
    applyHole(target.getBoundingClientRect());
    schedule();
    settle();
    const observer = new ResizeObserver(schedule);
    observer.observe(target);
    const phone = target.closest(".dc-phone");
    phone?.addEventListener("transitionend", settle);
    window.addEventListener("resize", schedule);
    // 捕获阶段监听任意容器的 scroll（页面内滚动容器不止 window）。
    window.addEventListener("scroll", schedule, true);
    return () => {
      if (raf) window.cancelAnimationFrame(raf);
      if (settleRaf) window.cancelAnimationFrame(settleRaf);
      observer.disconnect();
      phone?.removeEventListener("transitionend", settle);
      window.removeEventListener("resize", schedule);
      window.removeEventListener("scroll", schedule, true);
    };
  // sideHidden/inspectorHidden/scale 必须进依赖：左右栏显隐、整页缩放
  // 可能只改变画面位置、不改变尺寸，ResizeObserver 不会触发，视频与透明洞
  // 会留在旧位置。
  }, [embedded, state.zoom, state.rotated, state.sideHidden, state.inspectorHidden, state.scale]);

  useEffect(() => () => detachVideoRef.current?.(), []);

  // 投屏流在后端意外结束（server 退出 / 控制通道断开）时自动重连（最多 2 次，
  // 流存活 8s 后重置计数）。重连前必须真正停掉后端流：否则旧会话的 adb
  // reverse 隧道和 server 残留，下一次投屏会连到旧连接上，表现为反复自动断开。
  useEffect(() => {
    let unlisten: (() => void) | null = null;
    void listen<string>("native-video-error", ({ payload }) => {
      void stopNativeScrcpy();
      setEmbedded(false);
      setVideoSession(null);
      setVideoStats(null);
      setDiag(null);
      const reconnect = reconnectRef.current;
      window.clearTimeout(reconnect.resetTimer);
      if (reconnect.attempts < 2) {
        reconnect.attempts += 1;
        feedback(`投屏流中断 · ${payload} · 自动重连（${reconnect.attempts}/2）…`);
        window.clearTimeout(reconnect.timer);
        reconnect.timer = window.setTimeout(() => void embedRef.current(), 800);
      } else {
        feedback(`投屏流中断 · ${payload} · 自动重连未成功，请手动重启投屏`);
      }
    }).then(fn => {
      unlisten = fn;
    });
    return () => {
      unlisten?.();
      window.clearTimeout(reconnectRef.current.timer);
      window.clearTimeout(reconnectRef.current.resetTimer);
    };
  }, []);

  // 后端第一帧真正呈递后才打开透明洞；popup 模式不会收到该事件。
  useEffect(() => {
    let unlisten: (() => void) | null = null;
    void listen("native-video-first-frame", () => {
      if (!pendingHoleRef.current) return;
      updateVideoHole(pendingHoleRef.current);
      pendingHoleRef.current = null;
    }).then(fn => {
      unlisten = fn;
    });
    return () => unlisten?.();
  }, []);

  // 合成/原生路径不经过 WebCodecs 的 onSession，nativePoint 只能用 1080x2340
  // 回退值，而真实流可能是 590x1280 —— 点击坐标超出屏幕，设备完全无反应。
  // 后端在流建立时 emit 带真实尺寸的事件，这里同步到同一状态。
  useEffect(() => {
    let unlisten: (() => void) | null = null;
    void listen<NativeVideoSession>("native-video-opened", event => {
      layoutGeneration.current += 1;
      setVideoSession(event.payload);
    }).then(fn => {
      unlisten = fn;
    });
    return () => unlisten?.();
  }, []);

  // 卸载兜底：摘除页面透明洞（正常停止路径已处理，这里防组件被直接卸载）。
  useEffect(() => () => updateVideoHole(null), []);

  // 投屏中手机框宽高比跟随真实视频（设备旋转后自动横屏），避免横屏画面被竖框拉伸。
  const videoLandscape = !!videoSession && videoSession.width > videoSession.height;
  const landscape = embedded ? videoLandscape : state.rotated;
  const frameAspect =
    embedded && videoSession ? `${videoSession.width} / ${videoSession.height}` : undefined;

  const pill = (icon: IconName, label: string, action: () => void, className = "") => (
    <button type="button" className={className} aria-label={label} title={label} onClick={action}>
      <Icon name={icon} />
    </button>
  );

  return (
    <main className="dc-center">
      <header className="dc-center-head">
        <div className="dc-head-device">
          <h2>{headerTitle}</h2>
          <small>{headerSubtitle}</small>
        </div>
        <div className="dc-head-actions">
          <button type="button" className="dc-round" aria-label="显示或隐藏设备列表" title="设备列表" onClick={() => dispatch({ type: "toggle-side" })}><Icon name="sidebar" /></button>
          <button type="button" className="dc-round" aria-label="显示或隐藏 Inspector" title="Inspector" onClick={() => dispatch({ type: "toggle-inspector" })}><Icon name="inspector" /></button>
        </div>
      </header>

      <div className="dc-mirror-space">
        <div
          className={landscape ? "dc-phone landscape" : "dc-phone"}
          style={{
            transform: `scale(${state.zoom})`,
            ...(frameAspect ? { aspectRatio: frameAspect } : null)
          }}
          aria-label="示例设备画面"
        >
          <div className="dc-screen" ref={screenRef}>
            <canvas
              ref={canvasRef}
              width={1080}
              height={2340}
              style={{
                display: embedded ? "block" : "none",
                position: "absolute",
                inset: 0,
                width: "100%",
                height: "100%",
                zIndex: 8,
                background: "#000",
                pointerEvents: embedded ? "auto" : "none",
                touchAction: "none"
              }}
              onPointerDown={(event) => {
                event.currentTarget.setPointerCapture(event.pointerId);
                // 上一次抬手的 120ms 停顿内又按下：先把旧手势收尾，避免 DOWN/UP 交错。
                if (settleTimerRef.current) {
                  window.clearTimeout(settleTimerRef.current);
                  settleTimerRef.current = 0;
                  const pending = settlePointRef.current;
                  settlePointRef.current = null;
                  if (pending) void injectPoint("up", pending);
                }
                dragStartRef.current = nativePoint(event);
                dragMovedRef.current = false;
                touchActiveRef.current = true;
                void sendTouch("down", event);
              }}
              onPointerMove={(event) => {
                // 用 pointercapture 下 buttons 可能为 0（某些设备/触控板），
                // 改判"是否处于按下状态"而不是严格等 1，避免拖动突然中断丢 UP 之外的空转。
                if (event.buttons === 0 && event.pressure === 0) return;
                queueMove(event);
              }}
              onPointerUp={(event) => {
                finishTouch(event);
                if (event.currentTarget.hasPointerCapture(event.pointerId)) {
                  event.currentTarget.releasePointerCapture(event.pointerId);
                }
              }}
              onPointerCancel={(event) => {
                finishTouch(event);
              }}
              onLostPointerCapture={(event) => {
                // 窗口失焦/指针被系统收走时不会触发 pointerup，必须补发 UP，
                // 否则设备端手指永远按着，之后完全无法触屏。
                finishTouch(event);
              }}
              onWheel={queueWheel}
              onContextMenu={(event) => {
                if (!embedded) return;
                event.preventDefault();
                void tapKey(4, "返回键");
              }}
            />
            {videoStats && (
              <div
                style={{
                  position: "absolute",
                  left: 6,
                  top: 6,
                  zIndex: 9,
                  maxWidth: "calc(100% - 12px)",
                  padding: "3px 6px",
                  borderRadius: 6,
                  background: "rgba(0, 0, 0, 0.68)",
                  color: "#fff",
                  fontSize: 10,
                  lineHeight: 1.4,
                  pointerEvents: "none",
                  whiteSpace: "nowrap"
                }}
              >
                {videoStats.width}x{videoStats.height} · 包 {videoStats.packets} · 发 {videoStats.emitted} · 丢 {videoStats.dropped}
              </div>
            )}
            {diag && (
              <div
                style={{
                  position: "absolute",
                  left: 6,
                  top: videoStats ? 40 : 6,
                  zIndex: 9,
                  maxWidth: "calc(100% - 12px)",
                  padding: "3px 6px",
                  borderRadius: 6,
                  background: "rgba(0, 0, 0, 0.68)",
                  color: "#fff",
                  fontSize: 9,
                  lineHeight: 1.4,
                  pointerEvents: "none",
                  whiteSpace: "normal"
                }}
              >
                解 {diag.fps.toFixed(1)}fps · 帧距 p95 {diag.p95FrameIntervalMs.toFixed(1)}ms
                <br />队列峰 {diag.queuePeak} · 绘制累计 {diag.drawMsTotal.toFixed(0)}ms · 包/秒 {diag.packetsPerSec.toFixed(0)}
                <br />读包 p95 {diag.rustReadP95Ms.toFixed(1)}ms · 投递均 {diag.rustEmitAvgMs.toFixed(2)}ms · 读/秒 {diag.rustReadPerSec.toFixed(0)}
              </div>
            )}
            {!embedded && (
              <div className="dc-screen-empty">
                <span className="dc-screen-empty-icon" aria-hidden="true">
                  <Icon name="phone" size={38} />
                </span>
                <strong>{serial ? "未投屏" : "未连接设备"}</strong>
                <span className="dc-screen-empty-hint">
                  {serial
                    ? `点击下方播放按钮，把「${headerTitle}」投屏到此处`
                    : "连接 USB 真机或启动模拟器后即可投屏"}
                </span>
              </div>
            )}
          </div>
        </div>

        <div className="dc-zoom">
          {pill(embedded ? "stop" : "play", embedded ? "停止投屏" : "启动实机投屏", embedded ? stopRealDevice : embedRealDevice, "dc-zoom-button")}
          {pill("keyboard", "注入文本", () => setTextInputOpen((open) => !open), "dc-zoom-button")}
          {pill("zoomIn", "放大", () => dispatch({ type: "zoom", value: "in" }), "dc-zoom-button")}
          {pill("maximize", "适应屏幕", () => dispatch({ type: "zoom", value: "fit" }), "dc-zoom-button")}
          {pill("zoomOut", "缩小", () => dispatch({ type: "zoom", value: "out" }), "dc-zoom-button")}
        </div>

        {textInputOpen && (
          <div
            style={{
              position: "absolute",
              left: "50%",
              bottom: 64,
              transform: "translateX(-50%)",
              zIndex: 20,
              display: "flex",
              gap: 6,
              alignItems: "center",
              padding: 8,
              borderRadius: 10,
              background: "rgba(18, 18, 20, 0.94)",
              boxShadow: "0 8px 24px rgba(0,0,0,0.28)"
            }}
          >
            <input
              aria-label="注入到真机的文本"
              value={textInput}
              autoFocus
              onChange={(event) => setTextInput(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Enter") void submitText();
                if (event.key === "Escape") setTextInputOpen(false);
              }}
              style={{
                width: 220,
                padding: "6px 8px",
                border: "1px solid rgba(255,255,255,0.18)",
                borderRadius: 6,
                background: "#232326",
                color: "#fff",
                outline: "none"
              }}
            />
            <button type="button" onClick={() => void submitText()}>注入</button>
            <button type="button" onClick={() => setTextInputOpen(false)}>关闭</button>
          </div>
        )}
      </div>

      <footer className="dc-bottom">
        <span className="dc-pill dc-live">
          <i className="dc-led" aria-hidden="true" />
          <span data-live>{state.recording ? "REC" : "Live"}</span>
        </span>
        <div className="dc-pill">
          {pill("back", "返回键", () => void tapKey(4, "返回键"))}
          {pill("home", "主页键", () => void tapKey(3, "主页键"))}
          {pill("recent", "最近任务", () => void tapKey(187, "最近任务键"))}
        </div>
        <div className="dc-pill">
          {pill("camera", "截图", () => void handleCapture())}
          {pill("record", recordingBusy ? "录制中…" : "录制10秒", () => void handleRecord(), recordingBusy ? "recording" : "")}
        </div>
        <div className="dc-pill">
          {pill("volumeUp", "音量+", () => void tapKey(24, "音量+"))}
          {pill("volumeDown", "音量-", () => void tapKey(25, "音量-"))}
          {pill("power", "电源键", () => void tapKey(26, "电源键", () => setScreenOn(on => !on)))}
          {pill("bell", "通知栏", () => void runDeviceAction("通知栏", () => expandPanel("notification")))}
          {pill(
            screenOn ? "moon" : "sun",
            screenOn ? "息屏" : "亮屏",
            () =>
              void runDeviceAction(screenOn ? "息屏" : "亮屏", async () => {
                const next = !screenOn;
                const ok = await setScreenPower(next);
                if (ok) setScreenOn(next);
                return ok;
              })
          )}
        </div>
        <div className="dc-pill">
          {pill("rotate", "旋转设备", () => void runDeviceAction("旋转", rotateDevice))}
          {pill("mcp", "MCP 配置", () => dispatch({ type: "tab", value: "mcp" }))}
        </div>
      </footer>
    </main>
  );
}
