import { useCallback, useEffect, useLayoutEffect, useReducer, useRef, useState, type CSSProperties, type Dispatch, type MouseEvent } from "react";
import { getCurrentWindow, LogicalSize, PhysicalSize } from "@tauri-apps/api/window";
import { invoke } from "@tauri-apps/api/core";
import { DeviceList } from "./features/devices/DeviceList";
import { Inspector } from "./features/inspector/Inspector";
import { MirrorPanel } from "./features/mirror/MirrorPanel";
import type { MirrorWorkspaceStatus } from "./features/mirror/workspaceStatus";
import { readWorkspacePreferences, WORKSPACE_PREFERENCES_KEY } from "./workspacePreferences";
import { readAppStatus, type AppStatus } from "./hooks/useAppStatus";
import { consoleReducer, initialState, type ConsoleAction, type ConsoleState } from "./consoleState";
import { readDeviceInfo, type DiscoveredDeviceView } from "./hooks/useDevices";
import { setCompactLayout } from "./hooks/useMedia";
import { Icon } from "./components/Icon";

/** The full and compact layouts use the same discovery snapshot. */
function CompactDevicePicker({ state, dispatch, devices }: {
  state: ConsoleState;
  dispatch: Dispatch<ConsoleAction>;
  devices: DiscoveredDeviceView[];
}) {
  const selected = devices.find(d => d.serial === state.selectedSerial);
  const connected = !!selected && selected.usable;
  return (
    <>
      <span
        className={`dc-signal${connected ? " on" : ""}`}
        role="img"
        aria-label={connected ? "设备已连接" : "未连接设备"}
        title={connected ? "设备已连接" : "未连接设备"}
      />
      <span className="dc-compact-device-wrap">
        <select
          className="dc-compact-device"
          value={state.selectedSerial ?? ""}
          title="选择设备"
          aria-label="选择设备"
          onChange={event => dispatch({ type: "select-device", value: event.target.value || null })}
        >
          {!selected && (
            <option value={state.selectedSerial ?? ""} disabled>
              {state.selectedSerial ? "当前设备不可用" : devices.length ? "选择设备" : "未发现设备"}
            </option>
          )}
          {devices.map(device => (
            <option key={device.serial} value={device.serial}>{device.serial}{device.usable ? "" : "（不可用）"}</option>
          ))}
        </select>
        <Icon name="chevronDown" size={12} />
      </span>
    </>
  );
}

const FALLBACK_STATUS: AppStatus = {
  name: "Device Console",
  phase: "skeleton",
  devicesReady: false
};

const appWindow = getCurrentWindow();

interface VideoOnlyCapture {
  restoreSize: PhysicalSize;
  serial: string | null;
  aspect: number;
}

const startTitlebarDrag = (event: MouseEvent<HTMLElement>) => {
  const target = event.target as HTMLElement;
  if (target.closest("button, select, input, a")) return;
  void invoke<boolean>("device_console_report_drag")
    .then(handled => {
      if (!handled) void appWindow.startDragging();
    })
    .catch(() => void appWindow.startDragging());
};

const toggleMaximizeFromTitlebar = (event: MouseEvent<HTMLElement>) => {
  const target = event.target as HTMLElement;
  if (target.closest("button, select, input, a")) return;
  void appWindow.toggleMaximize();
};

export default function App() {
  const [preferences] = useState(() => {
    try { return readWorkspacePreferences(window.localStorage); } catch { return {}; }
  });
  const [state, dispatch] = useReducer(consoleReducer, preferences, ({ sidebarWidth: _width, ...layout }) => ({
    ...initialState, ...layout
  }));
  const [discoveredDevices, setDiscoveredDevices] = useState<DiscoveredDeviceView[]>([]);
  const [status, setStatus] = useState<AppStatus>(FALLBACK_STATUS);
  // 启动提示只在读状态时显示，不以固定延时阻塞已就绪的界面。
  const [booting, setBooting] = useState(true);
  const [sidebarWidth, setSidebarWidth] = useState<number | null>(preferences.sidebarWidth ?? null);
  const [mirrorStatus, setMirrorStatus] = useState<MirrorWorkspaceStatus | undefined>();
  const [diagnosticsOpen, setDiagnosticsOpen] = useState(false);
  const toggleDiagnostics = useCallback(() => setDiagnosticsOpen(open => !open), []);
  const [videoOnly, setVideoOnly] = useState<VideoOnlyCapture | null>(null);
  const [captureBusy, setCaptureBusy] = useState(false);
  const [captureError, setCaptureError] = useState("");
  const capturePreviousFocus = useRef<HTMLElement | null>(null);
  const captureInFlight = useRef(false);
  const restoreCaptureFocus = useRef(false);
  const captureRef = useRef<VideoOnlyCapture | null>(null);
  const compactLayoutKey = useRef("");
  const captureSourceRef = useRef(state);
  captureSourceRef.current = state;
  const [systemDark, setSystemDark] = useState(
    () => window.matchMedia("(prefers-color-scheme: dark)").matches
  );

  useEffect(() => {
    // Resize can emit continuously; persist once layout has settled.
    const save = window.setTimeout(() => {
      try {
        window.localStorage.setItem(WORKSPACE_PREFERENCES_KEY, JSON.stringify({
          viewMode: state.viewMode, tab: state.tab, sideHidden: state.sideHidden,
          inspectorHidden: state.inspectorHidden, compactRailHidden: state.compactRailHidden, sidebarWidth
        }));
      } catch { /* unavailable storage does not affect the workspace */ }
    }, 180);
    return () => window.clearTimeout(save);
  }, [state.viewMode, state.tab, state.sideHidden, state.inspectorHidden, state.compactRailHidden, sidebarWidth]);

  // 跟随系统：监听系统深浅色切换。
  useEffect(() => {
    const media = window.matchMedia("(prefers-color-scheme: dark)");
    const onChange = (event: MediaQueryListEvent) => setSystemDark(event.matches);
    media.addEventListener("change", onChange);
    return () => media.removeEventListener("change", onChange);
  }, []);

  // 外观映射为 CSS 消费的属性值：深色 → dark，浅色 → light，跟随系统 → 当前系统偏好。
  const resolvedAppearance =
    state.appearance === "跟随系统" ? (systemDark ? "dark" : "light")
      : state.appearance === "深色" ? "dark"
        : "light";

  const handleResizeStart = (event: MouseEvent<HTMLDivElement>) => {
    event.preventDefault();
    const aside = event.currentTarget.parentElement;
    if (!aside) return;
    const startX = event.clientX;
    const startWidth = aside.offsetWidth;
    const onMove = (ev: globalThis.MouseEvent) => {
      setSidebarWidth(Math.min(420, Math.max(150, startWidth + ev.clientX - startX)));
    };
    const onUp = () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  };

  // 设备画面宽高比缓存：选中设备时读取一次分辨率。切换模式时立即取用，
  // 避免 async 读取造成的「布局先变、窗口后变」中间过渡态。
  const aspectRef = useRef(1080 / 2376);
  useEffect(() => {
    if (!state.selectedSerial) return;
    let cancelled = false;
    void readDeviceInfo(state.selectedSerial)
      .then(info => {
        if (!cancelled && info.width && info.height) aspectRef.current = info.width / info.height;
      })
      .catch(() => { /* 保留上一次/默认宽高比 */ });
    return () => { cancelled = true; };
  }, [state.selectedSerial]);

  // Use the existing frameless top-level window as the selector target. Changing
  // its client size and chrome leaves the stream, renderer and canvas mounted.
  const captureWindowOwned = () => captureInFlight.current || captureRef.current !== null;
  const enterVideoOnly = async () => {
    const { viewMode, selectedSerial, videoAspect } = state;
    if (booting || viewMode !== "compact" || !videoAspect || !Number.isFinite(videoAspect)
      || videoAspect <= 0 || captureWindowOwned()) return;
    const sourceIsCurrent = () => {
      const current = captureSourceRef.current;
      return current.viewMode === "compact" && current.selectedSerial === selectedSerial
        && current.videoAspect === videoAspect;
    };
    const activeElement = document.activeElement;
    captureInFlight.current = true;
    setCaptureBusy(true);
    setCaptureError("");
    try {
      if (await appWindow.isMaximized()) {
        setCaptureError("无法进入纯画面模式 · 请先还原最大化窗口");
        return;
      }
      const restoreSize = await appWindow.innerSize();
      if (!sourceIsCurrent()) return;
      const stage = document.querySelector(".dc-mirror-space")?.getBoundingClientRect();
      if (!stage || stage.width <= 0 || stage.height <= 0) throw new Error("video area unavailable");
      const dpr = window.devicePixelRatio || 1;
      const width = Math.max(1, Math.round(Math.min(stage.width, stage.height * videoAspect) * dpr));
      const height = Math.max(1, Math.round(Math.min(stage.height, stage.width / videoAspect) * dpr));
      await appWindow.setSize(new PhysicalSize(width, height));
      try {
        const resized = await appWindow.innerSize();
        if (Math.abs(resized.width - width) > 1 || Math.abs(resized.height - height) > 1) {
          throw new Error("window did not fit the selected video size");
        }
        if (!sourceIsCurrent()) return;
        const next = { restoreSize, serial: selectedSerial, aspect: videoAspect };
        capturePreviousFocus.current = activeElement instanceof HTMLElement ? activeElement : null;
        captureRef.current = next;
        setVideoOnly(next);
      } finally {
        if (!captureRef.current) await appWindow.setSize(restoreSize);
      }
    } catch {
      setCaptureError("无法调整窗口以进入纯画面模式 · 请重试");
    } finally {
      captureInFlight.current = false;
      setCaptureBusy(false);
    }
  };

  const leaveVideoOnly = useCallback(async () => {
    const capture = captureRef.current;
    if (!capture || captureInFlight.current) return;
    captureInFlight.current = true;
    setCaptureBusy(true);
    // Restore the controls even if the OS rejects the old window size.
    captureRef.current = null;
    restoreCaptureFocus.current = true;
    setVideoOnly(null);
    try {
      await appWindow.setSize(capture.restoreSize);
    } catch {
      setCaptureError("无法还原窗口尺寸 · 可手动调整窗口");
    } finally {
      captureInFlight.current = false;
      setCaptureBusy(false);
    }
  }, []);

  useLayoutEffect(() => {
    if (!videoOnly && !captureBusy && restoreCaptureFocus.current) {
      restoreCaptureFocus.current = false;
      const previous = capturePreviousFocus.current;
      capturePreviousFocus.current = null;
      const focusTarget = previous && previous !== document.body && previous.isConnected
        && !previous.matches(":disabled") && previous.getClientRects().length > 0
        ? previous : document.querySelector<HTMLElement>(".dc-view-toggle:not(:disabled)");
      focusTarget?.focus({ preventScroll: true });
    }
  }, [videoOnly, captureBusy]);

  useEffect(() => {
    if (!captureError) return;
    const timer = window.setTimeout(() => setCaptureError(""), 5000);
    return () => window.clearTimeout(timer);
  }, [captureError]);

  // A disconnected/replaced stream or a changed aspect is no longer the frame
  // this window was fitted to. Return to normal rather than capturing blanks/bars.
  useEffect(() => {
    if (videoOnly && (state.viewMode !== "compact" || state.selectedSerial !== videoOnly.serial
      || state.videoAspect !== videoOnly.aspect)) {
      void leaveVideoOnly();
    }
  }, [videoOnly, state.viewMode, state.selectedSerial, state.videoAspect, leaveVideoOnly]);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing
        || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
      if (captureRef.current && (event.key === "Escape" || event.key === "F10")) {
        event.preventDefault();
        event.stopPropagation();
        if (!event.repeat) void leaveVideoOnly();
      } else if (event.key === "F10" && !booting && state.viewMode === "compact" && state.videoAspect) {
        event.preventDefault();
        event.stopPropagation();
        if (!event.repeat) void enterVideoOnly();
      }
    };
    // Capture phase: Escape/F10 are local, not Android input via MirrorPanel.
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  });

  // 切换界面模式时调整窗口尺寸：精简版收窄贴合投屏画面（纯视频 + 右侧操作栏），完整版恢复宽窗口。
  // chrome 尺寸用设计定值（标题栏 38 / 操作栏 46，精简版 mirror-space 无 padding），不量 DOM、
  // 不等待渲染，dispatch 切布局的同时就 setSize，窗口与布局同步变化。
  const fitWindowForMode = async (toCompact: boolean, railHidden: boolean) => {
    if (captureWindowOwned()) return;
    const win = appWindow;
    try {
      if (await win.isMaximized() && !captureWindowOwned()) await win.unmaximize();
    } catch { /* 状态查询失败不阻塞后续 */ }
    if (captureWindowOwned()) return;

    if (!toCompact) {
      // 完整版：窗口被压窄则拉宽到能容纳三栏。
      if (window.innerWidth < 900) {
        await win.setSize(new LogicalSize(1280, window.innerHeight)).catch(() => {});
      }
      return;
    }
    // chrome 尺寸实测（CSS 像素，含页面 zoom）：顶栏恒定存在；反馈栏在精简模式
    // display:none 时为 0；操作栏收起时不在布局中为 0。真实视频宽高比优先于设备
    // 物理分辨率（aspectRef）——scrcpy 裁掉导航栏等后两者不一致，按物理分辨率
    // 计算窗口宽度会使舞台高于画面所需，画面上下留出黑边。
    const aspect = state.videoAspect ?? aspectRef.current;
    const winH = window.innerHeight;
    const barH = document.querySelector(".dc-systembar")?.getBoundingClientRect().height ?? 38;
    const fb = document.querySelector(".dc-feedback");
    const fbH = fb && getComputedStyle(fb).display !== "none" ? fb.getBoundingClientRect().height : 0;
    const railW =
      document.querySelector(".dc-compact-rail")?.getBoundingClientRect().width ?? (railHidden ? 0 : 46);
    const stageH = winH - barH - fbH;
    if (stageH <= 0) return;
    const winW = Math.max(340, Math.round(stageH * aspect + railW));
    try {
      await win.setSize(new LogicalSize(winW, winH));
      console.log(`[view-fit] aspect=${aspect.toFixed(3)} winH=${winH} bar=${barH} fb=${fbH} rail=${railW} -> setSize(${winW}) 完成`);
    } catch (err) {
      console.warn("[view-fit] setSize 失败", err);
    }
  };

  // 精简模式下收起/展开右侧操作栏时，窗口宽度同步收窄/加宽一个栏宽；
  // 视频流真实宽高比到达（或旋转变化）时按新比例重适配窗口宽度，消除上下黑边。
  useEffect(() => {
    if (state.viewMode !== "compact") return;
    void fitWindowForMode(true, state.compactRailHidden);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [state.compactRailHidden, state.viewMode, state.videoAspect]);

  // 精简模式几何收归后端（方案二）：实测顶栏/操作栏的物理像素尺寸发给 Rust，
  // 主窗 WM_SIZE/移动时由后端按视频宽高比同步重算视频矩形，窗口拖动/缩放
  // 不再依赖前端矩形推送（错位无窗口期）。zoom≠1（画面带 transform，后端
  // 无法复算）或非精简模式时关闭，退回前端推送。
  useEffect(() => {
    if (status.liveMirrorSupported === false) return;
    let raf: number | null = null;
    const apply = () => {
      raf = null;
      const enabled = state.viewMode === "compact" && (videoOnly !== null || state.zoom === 1);
      const dpr = window.devicePixelRatio || 1;
      const bar = document.querySelector(".dc-systembar");
      const rail = document.querySelector(".dc-compact-rail");
      const fb = document.querySelector(".dc-feedback");
      // 反馈栏在精简模式 display:none（测得 0），显示时（旧版布局）实测扣除。
      const footerH =
        fb && getComputedStyle(fb).display !== "none"
          ? Math.round(fb.getBoundingClientRect().height * dpr)
          : 0;
      const titlebarH = videoOnly ? 0 : Math.round((bar?.getBoundingClientRect().height ?? 38) * dpr);
      const railW = videoOnly ? 0 : Math.round((rail?.getBoundingClientRect().width ?? 0) * dpr);
      const footer = videoOnly ? 0 : footerH;
      const key = enabled ? `${titlebarH}:${railW}:${footer}` : "disabled";
      if (key !== compactLayoutKey.current) {
        compactLayoutKey.current = key;
        void setCompactLayout(enabled, titlebarH, railW, footer).then(applied => {
          if (!applied && compactLayoutKey.current === key) compactLayoutKey.current = "";
        });
      }
    };
    // 同一帧多个 resize 合并为一次几何读取；DPI 跨屏后会按新的倍率重测。
    const schedule = () => {
      if (raf === null) raf = window.requestAnimationFrame(apply);
    };
    schedule();
    window.addEventListener("resize", schedule);
    return () => {
      if (raf !== null) window.cancelAnimationFrame(raf);
      window.removeEventListener("resize", schedule);
    };
  }, [state.viewMode, state.compactRailHidden, state.zoom, state.scale, videoOnly, status.liveMirrorSupported]);

  useEffect(() => {
    let cancelled = false;
    const timeout = window.setTimeout(() => {
      if (!cancelled) setBooting(false);
    }, 2000);
    const finishBoot = () => {
      window.clearTimeout(timeout);
      if (!cancelled) setBooting(false);
    };
    readAppStatus()
      .then(value => {
        if (!cancelled) setStatus(value);
        finishBoot();
      })
      .catch(finishBoot);
    return () => {
      cancelled = true;
      window.clearTimeout(timeout);
    };
  }, []);

  const compact = state.viewMode === "compact";
  const workspaceClass = [
    "dc-workspace",
    state.sideHidden ? "dc-side-hidden" : "",
    state.inspectorHidden ? "dc-inspector-hidden" : "",
    compact ? "dc-compact" : ""
  ].filter(Boolean).join(" ");

  return (
    <div
      className="dc-demo dc-polished"
      data-platform={state.platform}
      data-appearance={resolvedAppearance}
      data-contrast={state.contrast ? "true" : "false"}
      data-motion={state.motion ? "reduce" : "normal"}
      data-view-mode={state.viewMode}
      data-video-only={videoOnly ? "true" : undefined}
      style={{ zoom: videoOnly ? 1 : state.scale / 100 }}
    >
      <div className="dc-systembar" hidden={videoOnly !== null} onMouseDown={startTitlebarDrag} onDoubleClick={toggleMaximizeFromTitlebar} title="双击最大化 / 还原">
        <div className="dc-brand">
          <span className="dc-lights" aria-hidden="true"><i /><i /><i /></span>
          <span aria-hidden="true">▦</span>
          <span>{status.name}</span>
        </div>
        {compact && (
          <div className="dc-compact-left">
            <CompactDevicePicker state={state} dispatch={dispatch} devices={discoveredDevices} />
          </div>
        )}
        <div className="dc-platform">
          {compact && (
            <button
              type="button"
              className="dc-view-toggle"
              aria-label={state.compactRailHidden ? "展开操作栏" : "收起操作栏"}
              aria-pressed={!state.compactRailHidden}
              title={`${state.compactRailHidden ? "展开" : "收起"}右侧操作栏 · F10 进入纯画面`}
              disabled={captureBusy}
              onClick={() => dispatch({ type: "toggle-compact-rail" })}
            >
              <Icon name="inspector" />
            </button>
          )}
          <button
            type="button"
            className="dc-view-toggle"
            aria-label={compact ? "切换到完整模式" : "切换到精简模式"}
            title={compact ? "切换到完整模式（三栏）" : "切换到精简模式（仅投屏 + 操作栏）"}
            disabled={captureBusy}
            onClick={() => {
              const toCompact = state.viewMode === "full";
              dispatch({ type: "toggle-view" });
              if (!toCompact) void fitWindowForMode(false, state.compactRailHidden);
            }}
          >
            <Icon name={compact ? "apps" : "phone"} />
          </button>
          <div className="dc-window-controls">
            <button type="button" aria-label="最小化" title="最小化" onClick={() => void invoke("device_console_minimize_window")}>−</button>
            <button type="button" aria-label="最大化" title="最大化" onClick={() => void appWindow.toggleMaximize()}>□</button>
            <button type="button" aria-label="关闭" title="关闭" onClick={() => void appWindow.close()}>×</button>
          </div>
        </div>
      </div>

      {compact && !videoOnly && captureError && (
        <div className="dc-video-only-error" role="status">{captureError}</div>
      )}
      {videoOnly && (
        <button
          className="dc-exit-video-only"
          type="button"
          aria-label="退出纯画面截图模式"
          aria-keyshortcuts="Escape"
          onClick={() => void leaveVideoOnly()}
        >
          退出纯画面（Esc）
        </button>
      )}
      <div
        className={workspaceClass}
        style={sidebarWidth ? ({ "--dc-sidebar-width": `${sidebarWidth}px` } as CSSProperties) : undefined}
      >
        <DeviceList state={state} dispatch={dispatch} onResizeStart={handleResizeStart}
          onDevicesChange={setDiscoveredDevices} />
        <MirrorPanel state={state} dispatch={dispatch} videoOnly={videoOnly !== null}
          liveMirrorSupported={status.liveMirrorSupported} onWorkspaceStatus={setMirrorStatus}
          diagnosticsOpen={diagnosticsOpen} onToggleDiagnostics={toggleDiagnostics} />
        <Inspector state={state} dispatch={dispatch} mirrorStatus={mirrorStatus}
          selectedDeviceState={discoveredDevices.find(device => device.serial === state.selectedSerial)?.state} />
      </div>

      <div className="dc-feedback">
        <span data-feedback aria-live="polite">{state.feedback}</span>
        <span data-magnification>{state.zoom === 1 ? "适应窗口" : `${Math.round(state.zoom * 100)}%`}</span>
      </div>

      {booting && (
        <div className="dc-boot-overlay" role="status" aria-live="polite">
          <strong>正在加载控制台…</strong>
          <span>正在连接设备与工作台</span>
        </div>
      )}
    </div>
  );
}
