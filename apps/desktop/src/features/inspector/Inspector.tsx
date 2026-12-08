import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type Dispatch, type KeyboardEvent, type ReactElement, type SetStateAction } from "react";
import {
  TABS,
  type Appearance,
  type ConsoleAction,
  type ConsoleState,
  type InspectorTab
} from "../../consoleState";
import { readCapabilities, type CapabilityView } from "../../hooks/useCapabilities";
import { listDeviceAppsDetailed, readDeviceInfo, type DeviceAppEntry, type DeviceInfoView } from "../../hooks/useDevices";
import {
  NATIVE_SCRCPY_SERVER,
  getRendererPreference,
  setRendererPreference,
  type RendererPreference,
  type VideoProfileScope
} from "../../hooks/useMedia";
import { installApp, launchApp, resolveApp, stopApp, uninstallApp } from "../../hooks/useAppControl";
import { captureAccessibility, type AccessibilitySnapshotView } from "../../hooks/useAccessibility";
import { readDeviceLogs, type DeviceLogView } from "../../hooks/useDeviceLogs";
import { buildProject, cancelBuild, inspectProject, installBuild, type BuildRunView, type ProjectPlanView } from "../../hooks/useProjectBuild";
import { useMcpStatus } from "../../hooks/useApprovals";
import { McpPanel } from "./McpPanel";
import { isEmulatorSerial, virtualizationStatus } from "../../hooks/useAvd";
import { Icon } from "../../components/Icon";
import { formatVideoProfile, MirrorVideoSettings } from "./MirrorVideoSettings";
import type { MirrorWorkspaceStatus } from "../mirror/workspaceStatus";
import "./inspector.css";

interface Props {
  state: ConsoleState;
  dispatch: Dispatch<ConsoleAction>;
  mirrorStatus?: MirrorWorkspaceStatus;
  selectedDeviceState?: string | null;
}

// Keep reducer IDs stable; these shorter labels fit the narrow Inspector.
const tabLabels: Partial<Record<InspectorTab, string>> = { info: "设备", crashes: "日志" };
const mirrorPhases: Record<MirrorWorkspaceStatus["phase"], string> = {
  idle: "未启动", connecting: "连接中", ready: "已连接",
  retrying: "重试中", failed: "连接失败", unsupported: "不支持"
};

function formatAdbState(state: string | null | undefined): string {
  switch (state) {
    case "device": return "已连接";
    case "unauthorized": return "未授权";
    case "offline": return "离线";
    default: return state || "未知";
  }
}

type DeviceSelection = { serial: string | null };

// Scope data to this selection, not just the serial: A → B → A is a new selection.
function useDeviceValue<T>(selection: DeviceSelection, initial: T) {
  const [entry, setEntry] = useState<{ selection: DeviceSelection; value: T }>();
  const setValue = useCallback((value: SetStateAction<T>) => setEntry(previous => ({
    selection,
    value: typeof value === "function"
      ? (value as (previous: T) => T)(previous?.selection === selection ? previous.value : initial)
      : value
  })), [initial, selection]);
  return [entry?.selection === selection ? entry.value : initial, setValue] as const;
}

export function Inspector({ state, dispatch, mirrorStatus, selectedDeviceState }: Props) {
  const visible = state.viewMode === "full" && !state.inspectorHidden;
  const infoActive = visible && state.tab === "info";
  const appsActive = visible && state.tab === "apps";
  const mcpActive = visible && state.tab === "mcp";
  const mcpStatus = useMcpStatus();
  const pendingMcp = mcpStatus?.pendingCount ?? 0;
  const [mcpFeedback, setMcpFeedback] = useState("");
  const settingsActive = visible && state.tab === "settings";
  const realSerial = state.selectedSerial;
  const selection = useMemo(() => ({ serial: realSerial }), [realSerial]);
  const activeSelection = useRef<DeviceSelection | null>(null);
  const isCurrentDevice = useCallback(() => activeSelection.current === selection, [selection]);
  useLayoutEffect(() => {
    activeSelection.current = selection;
    return () => { activeSelection.current = null; };
  }, [selection]);
  const session = realSerial && mirrorStatus?.serial === realSerial ? mirrorStatus : undefined;
  const tabNodes = useRef<Partial<Record<InspectorTab, HTMLButtonElement | null>>>({});
  const paneNodes = useRef<Partial<Record<InspectorTab, HTMLElement | null>>>({});
  const scrollPositions = useMemo<Partial<Record<InspectorTab, number>>>(() => ({}), [selection]);
  const [localFeedback, setLocalFeedback] = useDeviceValue<Partial<Record<InspectorTab, string>> | null>(selection, null);
  const [settingsFeedback, setSettingsFeedback] = useState("");
  const reportDevice = useCallback((tab: InspectorTab, text: string) => {
    if (isCurrentDevice()) setLocalFeedback(previous => ({ ...previous, [tab]: text }));
  }, [isCurrentDevice, setLocalFeedback]);

  useLayoutEffect(() => {
    const pane = paneNodes.current[state.tab];
    if (visible && pane) pane.scrollTop = scrollPositions[state.tab] ?? 0;
  }, [state.tab, visible, scrollPositions]);

  const onTabKeyDown = (event: KeyboardEvent<HTMLButtonElement>, index: number) => {
    if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey || event.nativeEvent.isComposing) return;
    let nextIndex: number;
    switch (event.key) {
      case "ArrowLeft": nextIndex = (index + TABS.length - 1) % TABS.length; break;
      case "ArrowRight": nextIndex = (index + 1) % TABS.length; break;
      case "Home": nextIndex = 0; break;
      case "End": nextIndex = TABS.length - 1; break;
      default: return;
    }
    event.preventDefault();
    event.stopPropagation();
    const tab = TABS[nextIndex].id;
    tabNodes.current[tab]?.focus({ preventScroll: true });
    dispatch({ type: "tab", value: tab });
  };

  const videoScope = realSerial && isEmulatorSerial(realSerial) ? "emulator" : "physical";
  const [visitedScopes, setVisitedScopes] = useState<VideoProfileScope[]>([]);
  const [capabilities, setCapabilities] = useState<CapabilityView[]>([]);
  const [deviceDetails, setDeviceDetails] = useDeviceValue<{ info?: DeviceInfoView; error?: string } | null>(selection, null);
  const deviceInfo = deviceDetails?.info;
  const [rendererPreference, setRendererPreferenceState] = useState<RendererPreference | null>(null);
  const [rendererSaving, setRendererSaving] = useState(false);

  useEffect(() => {
    if (settingsActive) {
      setVisitedScopes(previous => previous.includes(videoScope) ? previous : [...previous, videoScope]);
    }
  }, [settingsActive, videoScope]);

  useEffect(() => {
    let cancelled = false;
    void getRendererPreference().then(value => {
      if (!cancelled) setRendererPreferenceState(value);
    }, error => {
      if (!cancelled) setSettingsFeedback(`读取下次应用启动模式失败 · ${String(error)}`);
    });
    return () => { cancelled = true; };
  }, []);
  const [appsResult, setAppsResult] = useDeviceValue<{
    entries: DeviceAppEntry[] | null;
    error: string | null;
  } | null>(selection, null);
  const deviceApps = appsResult?.entries ?? null;
  const appsError = appsResult?.error ?? null;
  const [appsLoading, setAppsLoading] = useDeviceValue(selection, false);
  const [appBusy, setAppBusy] = useDeviceValue<string | null>(selection, null);
  const [appQuery, setAppQuery] = useDeviceValue(selection, "");
  const [apkPath, setApkPath] = useDeviceValue(selection, "");
  const [virtualization, setVirtualization] = useState<string | null>(null);
  const [virtualizationBusy, setVirtualizationBusy] = useState(false);
  const [snapshot, setSnapshot] = useDeviceValue<AccessibilitySnapshotView | null>(selection, null);
  const [snapshotBusy, setSnapshotBusy] = useDeviceValue(selection, false);
  const [logView, setLogView] = useDeviceValue<DeviceLogView | null>(selection, null);
  const [logFilter, setLogFilter] = useDeviceValue(selection, "");
  const [logBusy, setLogBusy] = useDeviceValue(selection, false);
  const [crashOnly, setCrashOnly] = useDeviceValue(selection, false);
  const [logContext, setLogContext] = useDeviceValue(selection, false);
  const [projectPath, setProjectPath] = useState("");
  const [projectPlan, setProjectPlan] = useState<ProjectPlanView | null>(null);
  const [confirmedProjectPath, setConfirmedProjectPath] = useState<string | null>(null);
  const projectTrusted = projectPlan !== null && confirmedProjectPath === projectPlan.path;
  const [projectTask, setProjectTask] = useState("assembleDebug");
  const [buildRun, setBuildRun] = useState<BuildRunView | null>(null);
  const [buildBusy, setBuildBusy] = useState(false);

  useEffect(() => {
    if (!infoActive) return;
    let cancelled = false;
    readCapabilities().then(value => {
      if (!cancelled) setCapabilities(value);
    });
    return () => { cancelled = true; };
  }, [infoActive]);

  useEffect(() => {
    if (!infoActive || !realSerial) return;
    let cancelled = false;
    void readDeviceInfo(realSerial).then(info => {
      if (!cancelled && isCurrentDevice()) setDeviceDetails({ info });
    }, error => {
      if (!cancelled && isCurrentDevice()) setDeviceDetails({ error: String(error) });
    });
    return () => { cancelled = true; };
  }, [infoActive, realSerial, isCurrentDevice, setDeviceDetails]);

  const appsRequest = useRef(0);
  const refreshApps = useCallback(async (quiet = false) => {
    if (!realSerial || !isCurrentDevice()) return;
    const request = ++appsRequest.current;
    const isCurrent = () => request === appsRequest.current && isCurrentDevice();
    setAppsLoading(true);
    if (!quiet) reportDevice("apps", "正在刷新应用列表…");
    try {
      const entries = await listDeviceAppsDetailed(realSerial, NATIVE_SCRCPY_SERVER);
      if (!isCurrent()) return;
      setAppsResult({ entries, error: null });
      if (!quiet) reportDevice("apps", `应用列表已刷新 · ${entries.length} 个第三方应用`);
    } catch (error) {
      if (!isCurrent()) return;
      setAppsResult(previous => ({ entries: previous?.entries ?? null, error: String(error) }));
      if (!quiet) reportDevice("apps", "刷新应用列表失败");
    } finally {
      if (isCurrent()) setAppsLoading(false);
    }
  }, [realSerial, isCurrentDevice, setAppsLoading, setAppsResult, reportDevice]);
  useEffect(() => {
    if (appsActive && !appsResult && !appsLoading) void refreshApps(true);
  }, [appsActive, appsResult, appsLoading, refreshApps]);


  const feedback = (value: string) => dispatch({ type: "feedback", value });
  const pushEvent = (name: string, detail: string, time = "刚完成") =>
    dispatch({ type: "push-event", value: { name, detail, time } });

  const handleAccessibility = async () => {
    if (!realSerial || snapshotBusy || !isCurrentDevice()) return;
    setSnapshotBusy(true);
    reportDevice("info", "正在抓取 UI 树…");
    try {
      const value = await captureAccessibility(realSerial);
      if (!isCurrentDevice()) return;
      if (value.serial !== realSerial) {
        reportDevice("info", "快照失败 · 返回设备与当前选择不匹配");
        return;
      }
      setSnapshot(value);
      reportDevice("info", `可访问性快照 · ${value.nodes.length} 节点 · gen ${value.generation}`);
    } catch (error) {
      reportDevice("info", `快照失败 · ${String(error)}`);
    } finally {
      if (isCurrentDevice()) setSnapshotBusy(false);
    }
  };

  const canRunAppAction = () => !appBusy && !appsLoading && isCurrentDevice();
  const handleLaunch = async (packageName: string) => {
    if (!realSerial || !canRunAppAction()) return;
    setAppBusy(packageName);
    reportDevice("apps", `正在启动 ${packageName}…`);
    try {
      const target = await resolveApp(realSerial, packageName);
      if (!isCurrentDevice()) return;
      if (!target.launchable || !target.component) {
        reportDevice("apps", `无法启动 ${packageName} · ${target.reason ?? "没有可启动的 Activity"}`);
        return;
      }
      await launchApp(realSerial, packageName);
      if (!isCurrentDevice()) return;
      pushEvent("launch_app", packageName);
      reportDevice("apps", `已启动 ${target.component}`);
    } catch (error) {
      reportDevice("apps", `启动失败 · ${String(error)}`);
    } finally {
      if (isCurrentDevice()) setAppBusy(null);
    }
  };

  const handleStop = async (packageName: string) => {
    if (!realSerial || !canRunAppAction()) return;
    setAppBusy(packageName);
    reportDevice("apps", `正在结束 ${packageName}…`);
    try {
      await stopApp(realSerial, packageName);
      if (!isCurrentDevice()) return;
      pushEvent("stop_app", packageName);
      reportDevice("apps", `已结束 ${packageName}`);
    } catch (error) {
      reportDevice("apps", `结束失败 · ${String(error)}`);
    } finally {
      if (isCurrentDevice()) setAppBusy(null);
    }
  };

  const handleUninstall = async (packageName: string) => {
    if (!realSerial || !canRunAppAction()) return;
    if (!window.confirm(`确认从 ${realSerial} 卸载 ${packageName}？此操作不可撤销。`) || !isCurrentDevice()) return;
    setAppBusy(packageName);
    reportDevice("apps", `正在卸载 ${packageName}…`);
    try {
      await uninstallApp(realSerial, packageName);
      if (!isCurrentDevice()) return;
      pushEvent("uninstall_app", packageName);
      reportDevice("apps", `已卸载 ${packageName}`);
      setAppsResult(previous => previous?.entries
        ? { ...previous, entries: previous.entries.filter(entry => entry.package !== packageName) } : previous);
    } catch (error) {
      reportDevice("apps", `卸载失败 · ${String(error)}`);
    } finally {
      if (isCurrentDevice()) setAppBusy(null);
    }
  };

  const handleInstall = async () => {
    const path = apkPath.trim();
    if (!realSerial || !canRunAppAction() || !path) return;
    setAppBusy("install");
    reportDevice("apps", `正在安装 ${path}…`);
    try {
      await installApp(realSerial, path);
      if (!isCurrentDevice()) return;
      pushEvent("install_app", path);
      reportDevice("apps", `已安装 ${path}`);
      setApkPath("");
      await refreshApps(true);
    } catch (error) {
      reportDevice("apps", `安装失败 · ${String(error)}`);
    } finally {
      if (isCurrentDevice()) setAppBusy(null);
    }
  };

  const handleCheckVirtualization = async () => {
    setVirtualizationBusy(true);
    try {
      const virt = await virtualizationStatus();
      setVirtualization(virt);
      setSettingsFeedback(`虚拟化 ${virt}`);
    } catch (error) {
      setSettingsFeedback(`检测虚拟化失败 · ${String(error)}`);
    } finally {
      setVirtualizationBusy(false);
    }
  };

  const handleRendererPreference = async (next: RendererPreference) => {
    if (rendererSaving || rendererPreference === next) return;
    setRendererSaving(true);
    setSettingsFeedback("正在保存下次应用启动模式…");
    try {
      const previous = window.localStorage.getItem("slate.native");
      if (!await setRendererPreference(next)) {
        if (previous === null) window.localStorage.removeItem("slate.native");
        else window.localStorage.setItem("slate.native", previous);
        setSettingsFeedback("未能保存启动模式 · 保留原设置");
        return;
      }
      setRendererPreferenceState(next);
      setSettingsFeedback("启动模式已保存 · 重启应用后生效");
    } catch (error) {
      setSettingsFeedback(`保存启动模式失败 · ${String(error)}`);
    } finally {
      setRendererSaving(false);
    }
  };

  const infoRow = (key: string, value: string) => (
    <div className="dc-row" key={key}>
      <span>{key}</span>
      <span className="dc-value">{value}</span>
    </div>
  );

  const settingsPane = () => (
    <>
    <h3>当前投屏</h3>
    <div className="dc-group">
      {infoRow("渲染器", session?.renderer || "未知")}
      {infoRow("画质", formatVideoProfile(session?.profile))}
    </div>
    <div className="dc-group">
      <div className="dc-row">
        <label htmlFor="dc-renderer">下次应用启动模式</label>
        <select
          id="dc-renderer"
          value={rendererPreference ?? ""}
          disabled={rendererSaving || rendererPreference === null}
          onChange={event => void handleRendererPreference(event.target.value as RendererPreference)}
        >
          {rendererPreference === null && <option value="">未知</option>}
          <option value="web">Web 模式（WebCodecs）</option>
          <option value="composition">原生合成（DirectComposition）</option>
        </select>
      </div>
      <div className="dc-row"><span className="dc-hint">仅在应用重启后生效。</span></div>
    </div>
    {state.platform === "windows" && (["physical", "emulator"] as const)
      .filter(scope => visitedScopes.includes(scope) || (scope === videoScope && settingsActive))
      .map(scope => (
        <MirrorVideoSettings key={scope} scope={scope} active={settingsActive} selected={scope === videoScope} />
      ))}
    <div className="dc-group">
      <div className="dc-row">
        <label htmlFor="dc-appearance">外观</label>
        <select
          id="dc-appearance"
          value={state.appearance}
          onChange={event => dispatch({ type: "settings", patch: { appearance: event.target.value as Appearance } })}
        >
          <option>浅色</option><option>深色</option><option>跟随系统</option>
        </select>
      </div>
      <div className="dc-row">
        <label htmlFor="dc-scale">文字大小</label>
        <input
          id="dc-scale"
          type="range"
          min={85}
          max={130}
          value={state.scale}
          onChange={event => dispatch({ type: "settings", patch: { scale: Number(event.target.value) } })}
        />
      </div>
      <div className="dc-row">
        <label htmlFor="dc-motion">减少动态效果</label>
        <input
          id="dc-motion"
          type="checkbox"
          checked={state.motion}
          onChange={event => dispatch({ type: "settings", patch: { motion: event.target.checked } })}
        />
      </div>
      <div className="dc-row">
        <label htmlFor="dc-contrast">提高对比度</label>
        <input
          id="dc-contrast"
          type="checkbox"
          checked={state.contrast}
          onChange={event => dispatch({ type: "settings", patch: { contrast: event.target.checked } })}
        />
      </div>
    </div>
    <h3>Android 模拟器（AVD）</h3>
    <div className="dc-group">
      <div className="dc-row">
        <span>虚拟化 {virtualization ?? "未检测"} · 官方 SDK CLI</span>
        <button type="button" className="dc-small-button" disabled={virtualizationBusy} onClick={() => void handleCheckVirtualization()}>
          {virtualizationBusy ? "检测中…" : "检测虚拟化"}
        </button>
      </div>
      <div className="dc-row">
        <span className="dc-runtime">在设备列表无窗口启动 AVD；Windows 可在中央舞台投屏。外部实例的窗口保持不变。</span>
        {state.sideHidden && (
          <button type="button" className="dc-small-button" onClick={() => dispatch({ type: "toggle-side" })}>显示设备列表</button>
        )}
      </div>
    </div>
    </>
  );

  const infoPane = () => (
    <>
      {!realSerial && (
        <div className="dc-empty">
          <span aria-hidden="true">◌</span>
          <span>未选择设备</span>
          <span className="dc-runtime">在左侧设备列表选择一台已连接设备</span>
        </div>
      )}
      {realSerial && (
        <>
          <h3 id="dc-device-card-title">设备 · ADB</h3>
          <div className="dc-group" role="group" aria-labelledby="dc-device-card-title">
            {infoRow("序列号", realSerial)}
            {infoRow("ADB 状态", formatAdbState(selectedDeviceState))}
            {infoRow("型号", deviceInfo?.model ?? "未知")}
            {infoRow("Android", deviceInfo?.release ?? "未知")}
            {infoRow("API", deviceInfo?.apiLevel ?? "未知")}
            {infoRow("ABI", deviceInfo?.abi ?? "未知")}
            {infoRow("密度", deviceInfo?.density ?? "未知")}
            {infoRow(
              "分辨率",
              deviceInfo?.width && deviceInfo?.height
                ? `${deviceInfo.width} × ${deviceInfo.height}`
                : "未知"
            )}
            {infoRow(
              "电量",
              deviceInfo?.batteryLevel != null ? `${deviceInfo.batteryLevel}%` : "未知"
            )}
            {infoRow("方向", deviceInfo?.rotation ?? "未知")}
            {!deviceDetails && infoRow("设备信息", "正在读取…")}
            {deviceDetails?.error && infoRow("读取设备信息失败", deviceDetails.error)}
          </div>
          <h3 id="dc-device-mirror-title">投屏状态</h3>
          <div className="dc-group" role="group" aria-labelledby="dc-device-mirror-title">
            {infoRow("会话", session ? mirrorPhases[session.phase] : "未知")}
            {infoRow("画面", session ? session.frameReady ? "已就绪" : "未就绪" : "未知")}
            {infoRow("控制", session?.controlReady == null ? "未知" : session.controlReady ? "已就绪" : "未就绪")}
            {infoRow("渲染器", session?.renderer || "未知")}
            {session?.error && infoRow("投屏错误", session.error)}
          </div>
          <div className="dc-group">
            <div className="dc-row">
              <span>可访问性快照</span>
              <button
                type="button"
                className="dc-small-button"
                disabled={snapshotBusy || !realSerial}
                onClick={() => void handleAccessibility()}
              >{snapshotBusy ? "读取中…" : "抓取 UI 树"}</button>
            </div>
            {snapshot && (
              <>
                {infoRow("来源", `${snapshot.source} · gen ${snapshot.generation}`)}
                {infoRow("节点", `${snapshot.nodes.length} · 旋转 ${snapshot.rotation}`)}
                <div className="dc-tree-preview">
                  {snapshot.nodes.slice(0, 40).map((node, index) => (
                    <div key={index} className="dc-tree-row" title={`${node.resourceId} ${node.bounds}`}>
                      <span>{node.password ? "••••••" : (node.text || node.contentDesc || node.class.split(".").pop() || "节点")}</span>
                      <small>{node.clickable ? "可点击" : node.scrollable ? "可滚动" : node.password ? "密码框" : node.enabled ? "普通" : "禁用"}</small>
                    </div>
                  ))}
                  {snapshot.nodes.length > 40 && (
                    <div className="dc-runtime">仅显示前 40 个节点 · 密码框内容已用占位标注</div>
                  )}
                </div>
              </>
            )}
          </div>
        </>
      )}
      <h3>宿主能力</h3>
      <div className="dc-group">
        {capabilities.length
          ? capabilities.map(capability =>
              infoRow(
                capability.name,
                `${capability.state}${capability.reason ? ` · ${capability.reason}` : ""}`
              )
            )
          : infoRow("后端", "未获取 · 预览环境未运行 Tauri 命令")}
      </div>
    </>
  );

  const appsPane = () => {
    if (!realSerial) {
      return (
        <div className="dc-empty">
          <span aria-hidden="true">◌</span>
          <span>未选择设备</span>
          <span className="dc-runtime">在左侧选择一台已连接设备</span>
        </div>
      );
    }
    if (appsError && !deviceApps) {
      return (
        <div className="dc-empty">
          <span aria-hidden="true">!</span>
          <span>读取应用列表失败</span>
          <span className="dc-runtime">{appsError}</span>
          <button type="button" className="dc-small-button" disabled={appsLoading} onClick={() => void refreshApps()}>
            {appsLoading ? "读取中…" : "重试"}
          </button>
        </div>
      );
    }
    if (!deviceApps) {
      return (
        <div className="dc-empty">
          <span aria-hidden="true">◌</span>
          <span>正在读取应用…</span>
          <span className="dc-runtime">首次读取需在设备上解析应用名，可能要几秒钟</span>
        </div>
      );
    }
    const query = appQuery.trim().toLowerCase();
    const filteredApps = query ? deviceApps.filter(app =>
      app.label?.toLowerCase().includes(query) || app.package.toLowerCase().includes(query)
    ) : deviceApps;
    const disabled = appBusy !== null || appsLoading;
    return (
      <>
        <div className="dc-pane-toolbar">
          <span>第三方应用 · {query ? `${filteredApps.length} / ` : ""}{deviceApps.length} 个</span>
          <button
            type="button"
            className="dc-round"
            aria-label="刷新应用列表"
            title="刷新应用列表"
            disabled={disabled}
            onClick={() => void refreshApps()}
          >
            <Icon name="rotate" size={14} />
          </button>
        </div>
        {appsError && <div className="dc-runtime" role="status">刷新失败，仍显示上次读取结果 · {appsError}</div>}
        <div className="dc-group">
          <div className="dc-row">
            <label htmlFor="dc-app-search">搜索应用</label>
            <input
              id="dc-app-search"
              type="search"
              value={appQuery}
              placeholder="名称或包名"
              onChange={event => setAppQuery(event.target.value)}
            />
          </div>
          <div className="dc-row">
            <label htmlFor="dc-apk-path">安装 APK</label>
            <input
              id="dc-apk-path"
              value={apkPath}
              placeholder="本机 .apk 绝对路径"
              onChange={event => setApkPath(event.target.value)}
            />
            <button
              type="button"
              className="dc-small-button"
              disabled={disabled || !apkPath.trim()}
              onClick={() => void handleInstall()}
            >{appBusy === "install" ? "安装中…" : "安装"}</button>
          </div>
        </div>
        {deviceApps.length === 0 ? (
          <div className="dc-empty">
            <span aria-hidden="true">◌</span>
            <span>设备没有第三方应用</span>
            <span className="dc-runtime">{realSerial} · 系统应用不计入</span>
          </div>
        ) : filteredApps.length === 0 ? (
          <div className="dc-empty">
            <span>没有匹配的应用</span>
            <button type="button" className="dc-small-button" onClick={() => setAppQuery("")}>清除搜索</button>
          </div>
        ) : (
          <div className="dc-app-list">
            {filteredApps.map(app => {
              const title = app.label?.trim() || app.package.split(".").pop() || app.package;
              return (
                <div key={app.package} className="dc-app-row">
                  <span className="dc-app-tile" aria-hidden="true">{title.slice(0, 1)}</span>
                  <span className="dc-app-row-name">
                    <strong title={title}>{title}</strong>
                    <small title={app.package}>{app.package}</small>
                  </span>
                  <span className="dc-app-actions">
                    <button
                      type="button"
                      className="dc-small-button"
                      disabled={disabled || !app.launchable}
                      title={app.launchable ? undefined : "该应用没有可启动的入口"}
                      onClick={() => void handleLaunch(app.package)}
                    >启动</button>
                    <button
                      type="button"
                      className="dc-small-button"
                      disabled={disabled}
                      onClick={() => void handleStop(app.package)}
                    >结束</button>
                    <button
                      type="button"
                      className="dc-small-button danger"
                      disabled={disabled}
                      onClick={() => void handleUninstall(app.package)}
                    >卸载</button>
                  </span>
                </div>
              );
            })}
          </div>
        )}
      </>
    );
  };

  const handleReadLogs = async () => {
    if (!realSerial || logBusy || !isCurrentDevice()) return;
    setLogBusy(true);
    reportDevice("crashes", `正在读取 ${realSerial} 的日志…`);
    try {
      const view = await readDeviceLogs(realSerial, "", 300);
      if (!isCurrentDevice()) return;
      if (view.serial !== realSerial) {
        reportDevice("crashes", "读取日志失败 · 返回设备与当前选择不匹配");
        return;
      }
      setLogView(view);
      reportDevice("crashes", view.crashCount > 0
        ? `本窗口发现 ${view.crashCount} 条崩溃线索`
        : "本窗口未采集到崩溃线索 · 不代表设备没有崩溃");
    } catch (error) {
      reportDevice("crashes", `读取日志失败 · ${String(error)}`);
    } finally {
      if (isCurrentDevice()) setLogBusy(false);
    }
  };

  const logQuery = logFilter.trim().toLowerCase();
  const logLines = logView?.lines ?? [];
  const matches = new Set<number>();
  logLines.forEach((line, index) => {
    if ((!crashOnly || line.crashSource)
      && (!logQuery || line.text.toLowerCase().includes(logQuery) || line.crashSource?.toLowerCase().includes(logQuery))) {
      matches.add(index);
    }
  });
  const hasContext = matches.size > 0 && matches.size < logLines.length;
  const displayed = new Set(matches);
  if (logContext && hasContext) {
    for (const index of matches) {
      for (let neighbor = Math.max(index - 2, 0); neighbor < Math.min(index + 3, logLines.length); neighbor++) {
        displayed.add(neighbor);
      }
    }
  }
  const visibleLogLines = logLines.flatMap((line, index) => displayed.has(index) ? [{ ...line, index }] : []);

  const handleCopyLogs = async () => {
    if (!logView || !visibleLogLines.length || !isCurrentDevice()) return;
    const copy = [
      `设备: ${logView.serial} · ${logView.source} · ${visibleLogLines.length}/${logLines.length} 行${logView.truncated ? " · 已截断" : ""}`,
      ...visibleLogLines.map(line => `${line.crashSource ? `[${line.crashSource}] ` : ""}${line.text}`)
    ].join("\n");
    try {
      await navigator.clipboard.writeText(copy);
      reportDevice("crashes", `已复制 ${visibleLogLines.length} 行日志`);
    } catch {
      reportDevice("crashes", "无法写入剪贴板 · 可选中日志文本后手动复制");
    }
  };

  const crashesPane = () => (
    <>
      {!realSerial && (
        <div className="dc-empty">
          <span aria-hidden="true">◌</span>
          <span>请先选择 Android 设备</span>
          <span className="dc-runtime">支持已连接的真机和模拟器</span>
        </div>
      )}
      {realSerial && (
        <>
          <div className="dc-pane-toolbar">
            <span>logcat · {realSerial}</span>
            <button
              type="button"
              className="dc-small-button"
              disabled={logBusy}
              onClick={() => void handleReadLogs()}
            >
              {logBusy ? "读取中…" : logView ? "重新读取" : "读取日志"}
            </button>
          </div>
          <div className="dc-group">
            <div className="dc-row"><small className="dc-runtime">读取所选设备内的应用和系统日志，不含 Slate 的连接或投屏日志。</small></div>
            <div className="dc-row">
              <label htmlFor="dc-log-filter">搜索日志</label>
              <input
                id="dc-log-filter"
                type="search"
                value={logFilter}
                placeholder="在已读取的日志中搜索"
                onChange={event => {
                  setLogFilter(event.target.value);
                  setLogContext(false);
                }}
              />
            </div>
            <div className="dc-row">
              <label htmlFor="dc-crash-only">仅看崩溃线索</label>
              <input
                id="dc-crash-only"
                type="checkbox"
                checked={crashOnly}
                onChange={event => {
                  setCrashOnly(event.target.checked);
                  setLogContext(false);
                }}
              />
            </div>
          </div>
          {!logView && !logBusy && (
            <div className="dc-empty">
              <span aria-hidden="true">◌</span>
              <span>尚未读取日志</span>
              <span className="dc-runtime">点击「读取日志」抓取最近 300 行 logcat，崩溃行会高亮</span>
            </div>
          )}
          {logView && (
            <>
              <div className="dc-runtime">
                {logView.source} · 显示 {visibleLogLines.length}/{logLines.length} 行 · 崩溃线索 {logView.crashCount}
                {logView.truncated ? " · 已截断" : ""}
                {logView.crashCount === 0 ? " · 本窗口未采集到 ≠ 没有崩溃" : ""}
              </div>
              <div className="dc-inspector-log-actions">
                <button
                  type="button"
                  className="dc-small-button"
                  aria-pressed={logContext && hasContext}
                  title="显示每条匹配日志前后各两行"
                  disabled={!hasContext}
                  onClick={() => setLogContext(!logContext)}
                >{logContext && hasContext ? "隐藏上下文" : "显示上下文"}</button>
                <button
                  type="button"
                  className="dc-small-button"
                  disabled={visibleLogLines.length === 0}
                  onClick={() => void handleCopyLogs()}
                >复制当前日志</button>
              </div>
              {visibleLogLines.length ? (
                <div className="dc-log-preview" role="region" aria-label="日志内容" tabIndex={0}>
                  {visibleLogLines.map(line => (
                    <div key={line.index} className={`dc-log-row${line.crashSource ? " crash" : ""}`} title={line.text}>
                      {line.crashSource && <strong>{line.crashSource} </strong>}{line.text}
                    </div>
                  ))}
                </div>
              ) : (
                <div className="dc-empty">
                  <span>{logLines.length === 0 ? "本窗口未读取到日志" : "没有匹配的日志"}</span>
                </div>
              )}
            </>
          )}
        </>
      )}
    </>
  );

  const handleInspectProject = async () => {
    setProjectPlan(null);
    setConfirmedProjectPath(null);
    setBuildRun(null);
    setBuildBusy(true);
    try {
      const plan = await inspectProject(projectPath);
      setProjectPlan(plan);
      feedback(`已静态检查 ${plan.kind} 项目 · 未执行任何脚本`);
    } catch (error) {
      feedback(`项目检查失败 · ${String(error)}`);
    } finally {
      setBuildBusy(false);
    }
  };

  const handleBuildProject = async () => {
    if (!projectPlan) return;
    if (confirmedProjectPath !== projectPlan.path) {
      feedback("请先勾选信任此项目，再执行构建");
      return;
    }
    setBuildBusy(true);
    try {
      const run = await buildProject(projectPlan.path, projectTask, confirmedProjectPath);
      setBuildRun(run);
      if (run.phase === "cancelled") {
        feedback("构建已取消（仅结束本应用启动的进程树）");
      } else if (run.success) {
        feedback(run.artifact ? `构建完成 · 产物 ${run.artifact}` : "构建完成 · 但未找到 APK，无可安装产物");
      } else {
        feedback(`构建失败 · 见日志（丢弃 ${run.dropped} 行）`);
      }
    } catch (error) {
      feedback(`构建失败 · ${String(error)}`);
    } finally {
      setBuildBusy(false);
    }
  };

  const handleCancelBuild = async () => {
    try {
      const cancelled = await cancelBuild();
      feedback(cancelled ? "已请求取消构建" : "当前没有进行中的构建");
    } catch (error) {
      feedback(`取消失败 · ${String(error)}`);
    }
  };

  const handleInstallBuild = async () => {
    if (!projectPlan) return;
    if (!realSerial) {
      feedback("请先选择目标设备，再安装构建产物");
      return;
    }
    setBuildBusy(true);
    try {
      const result = await installBuild(projectPlan.path, realSerial, buildRun?.artifact ?? null);
      feedback(
        result.success
          ? `已安装到 ${result.serial}${result.split ? `（split ${result.files.length} 个）` : ""}`
          : `安装失败 · ${result.output || "adb 未返回 Success"}`
      );
    } catch (error) {
      feedback(`安装失败 · ${String(error)}`);
    } finally {
      setBuildBusy(false);
    }
  };

  const projectsPane = () => {
    const stepDone = (index: number) =>
      index < (projectPlan ? (buildRun ? 4 : projectTrusted ? 2 : 1) : 0);
    return (
      <>
        <div className="dc-group">
          <div className="dc-row">
            <label htmlFor="dc-project-path">项目目录</label>
            <input
              id="dc-project-path"
              value={projectPath}
              placeholder="D:\Projects\MyApp"
              disabled={buildBusy}
              onChange={event => {
                setProjectPath(event.target.value);
                setProjectPlan(null);
                setConfirmedProjectPath(null);
                setBuildRun(null);
              }}
              onKeyDown={event => {
                if (event.key === "Enter" && !buildBusy && projectPath.trim()) void handleInspectProject();
              }}
            />
            <button
              type="button"
              className="dc-small-button primary"
              disabled={buildBusy || !projectPath.trim()}
              onClick={() => void handleInspectProject()}
            >
              {buildBusy && !projectPlan ? "检查中…" : "静态检查"}
            </button>
          </div>
        </div>

        {!projectPlan && (
          <div className="dc-empty">
            <span aria-hidden="true">◌</span>
            <span>开发自测闭环：构建本机项目 → 装到设备 → 投屏验证</span>
            <span className="dc-runtime">
              输入本机 Android 项目目录后点「静态检查」。识别出 Gradle 项目后，可一键执行构建任务并把产物 APK 安装到当前选中设备，无需离开本窗口。
            </span>
            <span className="dc-runtime">静态检查只读取标记文件 · 执行构建前需显式勾选信任</span>
          </div>
        )}

        {projectPlan && (
          <>
            <div className="dc-group">
              {infoRow("类型", projectPlan.kind)}
              {infoRow("路径", projectPlan.path)}
              <div className="dc-row">
                <label htmlFor="dc-project-task">构建任务</label>
                <select id="dc-project-task" value={projectTask} onChange={event => setProjectTask(event.target.value)}>
                  {(projectPlan.tasks.length ? projectPlan.tasks : ["assembleDebug", "installDebug"]).map(task => (
                    <option key={task} value={task}>{task}</option>
                  ))}
                </select>
              </div>
              <div className="dc-row">
                <label htmlFor="dc-project-trust">信任此项目并执行脚本</label>
                <input
                  id="dc-project-trust"
                  type="checkbox"
                  checked={projectTrusted}
                  disabled={buildBusy || projectPlan.kind !== "gradle"}
                  onChange={event => setConfirmedProjectPath(event.target.checked ? projectPlan.path : null)}
                />
              </div>
            </div>
            <p className="dc-build-note">构建将在项目目录内运行 gradlew，参数固定；取消仅结束本应用启动的进程树。当前仅 Gradle；Xcode 未接入。</p>
            <div className="dc-row dc-build-actions">
              <button type="button" className="dc-small-button primary" disabled={buildBusy || !projectTrusted} onClick={() => void handleBuildProject()}>
                {buildBusy ? "构建中…" : "执行构建"}
              </button>
              <button type="button" className="dc-small-button" disabled={!buildBusy} onClick={() => void handleCancelBuild()}>
                取消构建
              </button>
              <button
                type="button"
                className="dc-small-button"
                disabled={buildBusy || !realSerial || !(buildRun?.artifact || buildRun?.artifactFiles?.length)}
                onClick={() => void handleInstallBuild()}
              >
                安装到设备
              </button>
            </div>
            {buildRun && (
              <>
                <div className="dc-runtime">
                  {buildRun.phase} · {buildRun.success ? "构建成功" : "构建失败"} · 有界日志 {buildRun.lines.length} 行{buildRun.dropped ? ` · 丢弃 ${buildRun.dropped} 行` : ""} · 任务 {buildRun.taskId}
                </div>
                {buildRun.artifact && <div className="dc-runtime">候选产物：{buildRun.artifact}</div>}
                <div className="dc-log-preview">
                  {buildRun.lines.map((line, index) => (
                    <div key={index} className="dc-log-row" title={line}>{line}</div>
                  ))}
                </div>
              </>
            )}
          </>
        )}

        <div className="dc-group dc-steps-card">
          <div className="dc-row dc-steps-head"><span>构建流程</span></div>
          <ol className="dc-build-steps">
            {["静态检查项目", "用户显式信任", "执行构建脚本", "核对产物并安装到设备"].map((label, index) => (
              <li key={label} className={stepDone(index) ? "done" : ""}>
                <span aria-hidden="true">{stepDone(index) ? "✓" : "○"}</span>{label}
              </li>
            ))}
          </ol>
        </div>
      </>
    );
  };

  const mcpPane = () => (
    <>
      <McpPanel active={mcpActive} selectedSerial={realSerial} agent={state.agent}
        onAgentChange={value => dispatch({ type: "agent", value })} onFeedback={setMcpFeedback} status={mcpStatus} />
      <div className="dc-activity-title">
        <span>本次工作区活动</span>
        <button type="button" onClick={() => dispatch({ type: "clear-events" })}>清除</button>
      </div>
      <div className="dc-group">
        {state.events.length ? state.events.map(event => (
          <div className="dc-activity" key={`${event.name}-${event.detail}-${event.time}`}>
            <span className="dc-check" aria-hidden="true">✓</span>
            <div className="dc-activity-copy"><strong>{event.name}</strong><small>{event.detail}</small></div>
            <span className="dc-runtime">{event.time}</span>
          </div>
        )) : <div className="dc-row"><span className="dc-value">本次会话暂无活动</span></div>}
      </div>
    </>
  );

  const panes: Record<InspectorTab, () => ReactElement> = {
    settings: settingsPane,
    info: infoPane,
    apps: appsPane,
    crashes: crashesPane,
    projects: projectsPane,
    mcp: mcpPane
  };
  const notice = state.tab === "settings" ? settingsFeedback
    : state.tab === "mcp" ? mcpFeedback : localFeedback?.[state.tab];

  return (
    <aside className="dc-inspector" aria-label="设备 Inspector">
      <div className="dc-tabs-wrap">
        <div className="dc-tabs" role="tablist" aria-label="Inspector 页面">
          {TABS.map((tab, index) => (
            <button
              key={tab.id}
              id={`inspector-tab-${tab.id}`}
              ref={node => { tabNodes.current[tab.id] = node; }}
              className="dc-tab"
              type="button"
              role="tab"
              aria-selected={state.tab === tab.id}
              aria-controls={`pane-${tab.id}`}
              tabIndex={(state.tab === tab.id || state.tab === "projects" && index === 0) ? 0 : -1}
              title={tabLabels[tab.id] ?? tab.label}
              aria-label={tab.id === "mcp" && pendingMcp > 0 ? `MCP · ${pendingMcp} 个待审批` : undefined}
              onClick={() => dispatch({ type: "tab", value: tab.id })}
              onKeyDown={event => onTabKeyDown(event, index)}
            >
              <Icon name={tab.icon} size={16} />
              <span>{tabLabels[tab.id] ?? tab.label}</span>
              {tab.id === "mcp" && pendingMcp > 0 && (
                <span className="dc-tab-badge" aria-hidden="true">{pendingMcp > 99 ? "99+" : pendingMcp}</span>
              )}
            </button>
          ))}
        </div>
      </div>

      {TABS.map(tab => (
        <section
          key={tab.id}
          id={`pane-${tab.id}`}
          ref={node => { paneNodes.current[tab.id] = node; }}
          className="dc-pane"
          role="tabpanel"
          aria-labelledby={`inspector-tab-${tab.id}`}
          hidden={!visible || state.tab !== tab.id}
          tabIndex={0}
          onScroll={event => {
            if (visible && state.tab === tab.id) scrollPositions[tab.id] = event.currentTarget.scrollTop;
          }}
        >
          {(visible && state.tab === tab.id || tab.id === "settings" && visitedScopes.length > 0)
            ? panes[tab.id]()
            : null}
        </section>
      ))}
      {visible && (
        <div className="dc-inspector-feedback" role="status" aria-live="polite" aria-atomic="true">
          {notice}
        </div>
      )}
    </aside>
  );
}
