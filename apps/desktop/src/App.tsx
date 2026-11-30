import { useEffect, useReducer, useState, type CSSProperties, type MouseEvent } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { invoke } from "@tauri-apps/api/core";
import { DeviceList } from "./features/devices/DeviceList";
import { Inspector } from "./features/inspector/Inspector";
import { MirrorPanel } from "./features/mirror/MirrorPanel";
import { readAppStatus, type AppStatus } from "./hooks/useAppStatus";
import { consoleReducer, initialState } from "./consoleState";

const FALLBACK_STATUS: AppStatus = {
  name: "Device Console",
  phase: "skeleton",
  devicesReady: false
};

const appWindow = getCurrentWindow();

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
  const [state, dispatch] = useReducer(consoleReducer, initialState);
  const [status, setStatus] = useState<AppStatus>(FALLBACK_STATUS);
  // WebView2 冷启动期间点击无法进入 DOM；首屏挂载后先显示加载提示，
  // 状态读取完成且至少 600ms 再撤掉，避免用户对着未就绪的界面操作。
  const [booting, setBooting] = useState(true);
  const [sidebarWidth, setSidebarWidth] = useState<number | null>(null);
  const [systemDark, setSystemDark] = useState(
    () => window.matchMedia("(prefers-color-scheme: dark)").matches
  );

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

  useEffect(() => {
    let cancelled = false;
    const started = performance.now();
    const finishBoot = () => {
      const wait = Math.max(0, 600 - (performance.now() - started));
      window.setTimeout(() => {
        if (!cancelled) setBooting(false);
      }, wait);
    };
    readAppStatus()
      .then(value => {
        if (!cancelled) setStatus(value);
        finishBoot();
      })
      .catch(finishBoot);
    return () => {
      cancelled = true;
    };
  }, []);

  const workspaceClass = [
    "dc-workspace",
    state.sideHidden ? "dc-side-hidden" : "",
    state.inspectorHidden ? "dc-inspector-hidden" : ""
  ].filter(Boolean).join(" ");

  return (
    <div
      className="dc-demo dc-polished"
      data-platform={state.platform}
      data-appearance={resolvedAppearance}
      data-contrast={state.contrast ? "true" : "false"}
      data-motion={state.motion ? "reduce" : "normal"}
      style={{ zoom: state.scale / 100 }}
    >
      <div className="dc-systembar" onMouseDown={startTitlebarDrag} onDoubleClick={toggleMaximizeFromTitlebar} title="双击最大化 / 还原">
        <div className="dc-brand">
          <span className="dc-lights" aria-hidden="true"><i /><i /><i /></span>
          <span aria-hidden="true">▦</span>
          <span>{status.name}</span>
        </div>
        <div className="dc-platform">
          <div className="dc-window-controls">
            <button type="button" aria-label="最小化" title="最小化" onClick={() => void invoke("device_console_minimize_window")}>−</button>
            <button type="button" aria-label="最大化" title="最大化" onClick={() => void appWindow.toggleMaximize()}>□</button>
            <button type="button" aria-label="关闭" title="关闭" onClick={() => void appWindow.close()}>×</button>
          </div>
        </div>
      </div>

      <div
        className={workspaceClass}
        style={sidebarWidth ? ({ "--dc-sidebar-width": `${sidebarWidth}px` } as CSSProperties) : undefined}
      >
        <DeviceList state={state} dispatch={dispatch} onResizeStart={handleResizeStart} />
        <MirrorPanel state={state} dispatch={dispatch} />
        <Inspector state={state} dispatch={dispatch} />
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
