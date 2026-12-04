import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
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
  Tab: 61,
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
  // 长按防抖：按下起点（视口坐标），移动小于阈值的 move 不注入，
  // 避免鼠标微抖不断刷新 Android 的长按计时。
  const pressStartRef = useRef<{ x: number; y: number } | null>(null);
  // 合成模式的透明洞要等第一帧呈递后再打开，避免启动瞬间露出桌面。
  const pendingHoleRef = useRef<{ left: number; top: number; width: number; height: number } | null>(null);
  const serialRef = useRef<string | null>(null);
  // 断流自动重连：attempts 计数（流存活 8s 后重置），embedRef 指向最新
  // embedRealDevice，避免事件监听闭包捕获旧渲染的函数。
  const reconnectRef = useRef({ attempts: 0, timer: 0, resetTimer: 0 });
  const embedRef = useRef<() => Promise<void>>(async () => {});
  // 用户手动停止投屏的设备序列号：阻止"停止后又被自动投屏拉起"，改选别台设备时失效。
  const manualStopRef = useRef<string | null>(null);
  // 最近一次下发给后端的表面矩形（x,y,w,h 字符串），布局同步 effect 与强制
  // 重同步共用：矩形未变时不重复 resizeNativeSurface，避免多余 ResizeBuffers。
  const surfaceKeyRef = useRef("");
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

  // manual=true 表示用户主动点停（区别于切设备时的程序化停流）：记住该设备，
  // 自动投屏 effect 不再拉起它，直到用户改选别的设备。
  const stopRealDevice = async (manual = false) => {
    detachVideoRef.current?.();
    detachVideoRef.current = null;
    updateVideoHole(null);
    const streamStopped = await stopNativeScrcpy();
    // 返回 false 只表示当前没有原生 surface（WebCodecs 模式恒为如此），不是失败。
    await destroyNativeSurface();
    pushEvent("stop_mirror", serialRef.current ?? "已断开", "实时");
    setEmbedded(false);
    if (manual) manualStopRef.current = serialRef.current;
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

  // 设备连接/选中后默认自动开始投屏，无需再点"启动投屏"按钮。
  // 例外：用户手动停止过的设备不自动拉起（manualStopRef），改选另一台设备时恢复自动投屏。
  useEffect(() => {
    const target = state.selectedSerial;
    if (!target || embedded || embeddingRef.current || switchingRef.current) return;
    if (manualStopRef.current === target) return;
    void embedRef.current();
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
      feedback(`截图并复制成功 · 已存至 ${shot.path}`);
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

  // 触摸逐事件直发：rAF 合并 + 抬手前 120ms 停顿会抹掉 Android 计算 fling
  // 所需的最近几帧速度，桌面左右翻页因此翻不动。回到原生 scrcpy 的手感。
  const sendTouch = async (action: "down" | "move" | "up", event: ReactPointerEvent<HTMLCanvasElement>) => {
    if (!embedded) return;
    event.preventDefault();
    // down 必须在画面内才开始；move/up 允许夹取到边缘，确保手势完整收尾。
    const point = nativePoint(event, action !== "down");
    if (!point) return;
    const ok = await nativeTouch(action, point.x, point.y, 0);
    if (!ok) {
      if (/control|not connected|write/i.test(lastNativeError)) {
        detachVideoRef.current?.();
        detachVideoRef.current = null;
        updateVideoHole(null);
        void stopNativeScrcpy();
        void destroyNativeSurface();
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

  // 滚轮逐事件直发，量纲对齐 scrcpy 官方 v5.0.1：
  //   SDL 一个鼠标档位 event->y = ±1 → 消息 vscroll = ±1（协议范围 [-16,16]）
  //   → 序列化除以 16 → wire 0.0625 → server 解码乘回 16 → AXIS_VSCROLL = ±1。
  // 我们的 inject_scroll 收 16.16 定点（65536 = wire 满幅 = AXIS 16），因此
  // 一个档位（浏览器 deltaY=100）只能发 65536/16 = 4096；之前发满幅是 16 倍，
  // 才会一下滚到底。触控板的小 delta 按比例累加，与 scrcpy 的分数值一致。
  const SCRCPY_SCROLL_UNIT = 65536 / 16; // 一个滚轮档 = AXIS ±1
  const sendWheel = (event: ReactWheelEvent<HTMLCanvasElement>) => {
    if (!embedded) return;
    event.preventDefault();
    const point = nativePoint(event);
    if (!point) return;
    const unit = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? 600 : 1;
    // 向下滚 deltaY>0 → 内容下移取负；100px = 一个鼠标档位。
    const norm = (value: number) =>
      Math.max(-1, Math.min(1, -value / 100)) * SCRCPY_SCROLL_UNIT;
    void nativeScroll(point.x, point.y, norm(event.deltaX * unit), norm(event.deltaY * unit));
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
      // Ctrl+V：把电脑剪贴板文本粘贴到手机（走 scrcpy set_clipboard+paste / inject_text）。
      // 其余组合键走 keycode + META_STATE，与 scrcpy 一致。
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
      let meta = 0;
      if (event.shiftKey) meta |= META_SHIFT;
      if (event.altKey) meta |= META_ALT;
      if (event.ctrlKey) meta |= META_CTRL;
      if (event.metaKey) meta |= META_META;
      const keycode = ANDROID_KEY_MAP[event.key] ?? ANDROID_KEY_MAP[event.key.toLowerCase()];
      // 有修饰键或已在映射表里的键走 keycode；down/up 必须带相同 meta，
      // 否则 Android 状态机错乱、组合键不生效。
      if (keycode !== undefined && (meta !== 0 || event.key.length !== 1)) {
        event.preventDefault();
        void nativeKey("down", keycode, meta).then((down) => {
          if (down) void nativeKey("up", keycode, meta);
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

  // 设备剪贴板变化 → 写入电脑剪贴板（scrcpy 的"手机复制 → 电脑粘贴"）。
  useEffect(() => {
    let unlisten: (() => void) | null = null;
    void listen<string>("device-clipboard-changed", event => {
      void navigator.clipboard?.writeText(event.payload).catch(() => {
        feedback("设备已复制 · 电脑剪贴板写入失败");
      });
    }).then(fn => {
      unlisten = fn;
    });
    return () => unlisten?.();
  }, []);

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
  }, [embedded, state.zoom, state.rotated, state.sideHidden, state.inspectorHidden, state.scale, videoSession]);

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

  useEffect(() => () => detachVideoRef.current?.(), []);

  // 投屏流在后端意外结束（server 退出 / 控制通道断开）时自动重连（最多 2 次，
  // 流存活 8s 后重置计数）。重连前必须真正停掉后端流：否则旧会话的 adb
  // reverse 隧道和 server 残留，下一次投屏会连到旧连接上，表现为反复自动断开。
  useEffect(() => {
    let unlisten: (() => void) | null = null;
    void listen<string>("native-video-error", ({ payload }) => {
      // 关闭透明洞并销毁视频层，回到默认占位页——否则断开后洞仍打开，
      // 最后一帧透过洞残留，看起来像"停在断开前的画面"。
      updateVideoHole(null);
      void stopNativeScrcpy();
      void destroyNativeSurface();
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
        // 重连额度耗尽后视同手动停止：阻止自动投屏 effect 立刻又把流拉起。
        manualStopRef.current = serialRef.current;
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

  const pill = (icon: IconName, label: string, action: () => void, className = "") => (
    <button type="button" className={className} aria-label={label} title={label} onClick={action}>
      <Icon name={icon} />
    </button>
  );

  return (
    <main className={compact ? "dc-center dc-compact-mode" : "dc-center"}>
      {!compact && (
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
      )}

      <div className="dc-mirror-space">
        <div
          className={landscape ? "dc-phone landscape" : "dc-phone"}
          style={{
            transform: `scale(${state.zoom})`,
            "--dc-ar": `${videoAspect}`
          } as CSSProperties}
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
                pressStartRef.current = { x: event.clientX, y: event.clientY };
                void sendTouch("down", event);
              }}
              onPointerMove={(event) => {
                // 用 pointercapture 下 buttons 可能为 0（某些设备/触控板），
                // 改判"是否处于按下状态"而不是严格等 1，避免拖动突然中断丢 UP 之外的空转。
                if (event.buttons === 0 && event.pressure === 0) return;
                const start = pressStartRef.current;
                if (start) {
                  const dx = event.clientX - start.x;
                  const dy = event.clientY - start.y;
                  // 微抖（<6px CSS 像素）不注入，让 Android 的长按计时不被重置。
                  if (dx * dx + dy * dy < 36) return;
                  pressStartRef.current = null; // 已越过阈值，后续 move 全部放行
                }
                void sendTouch("move", event);
              }}
              onPointerUp={(event) => {
                pressStartRef.current = null;
                void sendTouch("up", event);
                if (event.currentTarget.hasPointerCapture(event.pointerId)) {
                  event.currentTarget.releasePointerCapture(event.pointerId);
                }
              }}
              onPointerCancel={(event) => {
                pressStartRef.current = null;
                void sendTouch("up", event);
              }}
              onLostPointerCapture={(event) => {
                // 窗口失焦/指针被系统收走时不会触发 pointerup，必须补发 UP，
                // 否则设备端手指永远按着，之后完全无法触屏。
                pressStartRef.current = null;
                void sendTouch("up", event);
              }}
              onWheel={sendWheel}
              // 对齐 scrcpy：右键=返回键，中键=主页键。
              onAuxClick={(event) => {
                if (event.button !== 1 || !embedded) return;
                event.preventDefault();
                void tapKey(3, "主页键");
              }}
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
                    ? manualStopRef.current === serial
                      ? `点击下方播放按钮，把「${headerTitle}」投屏到此处`
                      : `正在把「${headerTitle}」自动投屏到此处…`
                    : "连接 USB 真机或启动模拟器后即可投屏"}
                </span>
              </div>
            )}
          </div>
        </div>

        <div className="dc-zoom">
          {pill(embedded ? "stop" : "play", embedded ? "停止投屏" : "启动实机投屏", embedded ? () => void stopRealDevice(true) : embedRealDevice, "dc-zoom-button")}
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

      {compact && !state.compactRailHidden && (
        <aside className="dc-compact-rail" aria-label="设备操作">
          {pill(embedded ? "stop" : "play", embedded ? "停止投屏" : "启动投屏", embedded ? () => void stopRealDevice(true) : embedRealDevice)}
          <span className="dc-rail-sep" aria-hidden="true" />
          {pill("back", "返回键", () => void tapKey(4, "返回键"))}
          {pill("home", "主页键", () => void tapKey(3, "主页键"))}
          {pill("recent", "最近任务", () => void tapKey(187, "最近任务键"))}
          <span className="dc-rail-sep" aria-hidden="true" />
          {pill("rotate", "旋转设备", () => void runDeviceAction("旋转", rotateDevice))}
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
          <span className="dc-rail-sep" aria-hidden="true" />
          {pill("volumeUp", "音量+", () => void tapKey(24, "音量+"))}
          {pill("volumeDown", "音量-", () => void tapKey(25, "音量-"))}
          <span className="dc-rail-sep" aria-hidden="true" />
          {pill("camera", "截图", () => void handleCapture())}
          {pill("record", recordingBusy ? "录制中…" : "录制10秒", () => void handleRecord(), recordingBusy ? "recording" : "")}
          <span className="dc-rail-sep" aria-hidden="true" />
          {pill("chevronRight", "收起操作栏", () => dispatch({ type: "toggle-compact-rail" }))}
        </aside>
      )}

      {!compact && (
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
      )}
    </main>
  );
}
