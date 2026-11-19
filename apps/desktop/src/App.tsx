import { useEffect, useReducer, useState } from "react";
import { DeviceList } from "./features/devices/DeviceList";
import { Inspector } from "./features/inspector/Inspector";
import { MirrorPanel } from "./features/mirror/MirrorPanel";
import { readAppStatus, type AppStatus } from "./hooks/useAppStatus";
import { consoleReducer, initialState, type HostPreview } from "./consoleState";

const FALLBACK_STATUS: AppStatus = {
  name: "Device Console",
  phase: "skeleton",
  devicesReady: false
};

export default function App() {
  const [state, dispatch] = useReducer(consoleReducer, initialState);
  const [status, setStatus] = useState<AppStatus>(FALLBACK_STATUS);

  useEffect(() => {
    let cancelled = false;
    readAppStatus().then(value => {
      if (!cancelled) setStatus(value);
    });
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    if (!state.building) return;
    const timer = window.setInterval(() => dispatch({ type: "build-tick" }), 550);
    return () => window.clearInterval(timer);
  }, [state.building]);

  const workspaceClass = [
    "dc-workspace",
    state.sideHidden ? "dc-side-hidden" : "",
    state.inspectorHidden ? "dc-inspector-hidden" : ""
  ].filter(Boolean).join(" ");

  return (
    <div
      className="dc-demo dc-polished"
      data-platform={state.platform}
      data-appearance={state.appearance}
      data-contrast={state.contrast ? "true" : "false"}
      data-motion={state.motion ? "reduce" : "normal"}
    >
      <div className="dc-systembar">
        <div className="dc-brand">
          <span className="dc-lights" aria-hidden="true"><i /><i /><i /></span>
          <span aria-hidden="true">▦</span>
          <span>{status.name}</span>
        </div>
        <div className="dc-platform">
          <span>预览平台</span>
          <select
            aria-label="预览平台"
            value={state.platform}
            onChange={event => dispatch({ type: "platform", value: event.target.value as HostPreview })}
          >
            <option value="windows">Windows</option>
            <option value="mac">macOS</option>
          </select>
          <span className="dc-window-controls" aria-hidden="true"><span>−</span><span>□</span><span>×</span></span>
        </div>
      </div>

      <div className={workspaceClass}>
        <DeviceList state={state} dispatch={dispatch} />
        <MirrorPanel state={state} dispatch={dispatch} />
        <Inspector state={state} dispatch={dispatch} />
      </div>

      <div className="dc-feedback">
        <span data-feedback aria-live="polite">{state.feedback}</span>
        <span data-magnification>{state.zoom === 1 ? "适应窗口" : `${Math.round(state.zoom * 100)}%`}</span>
      </div>
      <div className="dc-phase">阶段：{status.phase} · 真实媒体 / 设备 / MCP / 构建：NOT_RUN</div>
    </div>
  );
}
