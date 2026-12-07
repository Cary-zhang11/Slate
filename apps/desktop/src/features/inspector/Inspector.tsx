import { useEffect, useRef, useState, type Dispatch, type ReactElement } from "react";
import {
  TABS,
  type AgentKind,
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
import { exportDiagnostics, readBridgePath, readMcpEnabled, readTools, writeMcpEnabled, type BridgePathView, type ToolManifestView } from "../../hooks/useTools";
import { approveRequest, denyRequest, pendingApprovals, readApprovalEnabled, setApprovalEnabled, type ApprovalRequest } from "../../hooks/useApprovals";
import { isEmulatorSerial, virtualizationStatus } from "../../hooks/useAvd";
import { Icon } from "../../components/Icon";
import { MirrorVideoSettings } from "./MirrorVideoSettings";

interface Props {
  state: ConsoleState;
  dispatch: Dispatch<ConsoleAction>;
}

export function Inspector({ state, dispatch }: Props) {
  const visible = state.viewMode === "full" && !state.inspectorHidden;
  const infoActive = visible && state.tab === "info";
  const appsActive = visible && state.tab === "apps";
  const mcpActive = visible && state.tab === "mcp";
  const settingsActive = visible && state.tab === "settings";
  const realSerial = state.selectedSerial;
  const selectedSerial = useRef(realSerial);
  selectedSerial.current = realSerial;
  const videoScope = realSerial && isEmulatorSerial(realSerial) ? "emulator" : "physical";
  const [visitedScopes, setVisitedScopes] = useState<VideoProfileScope[]>([]);
  const [capabilities, setCapabilities] = useState<CapabilityView[]>([]);
  const [tools, setTools] = useState<ToolManifestView | null>(null);
  const [deviceInfo, setDeviceInfo] = useState<DeviceInfoView | null>(null);
  const [rendererPreference, setRendererPreferenceState] = useState<RendererPreference>(() =>
    window.localStorage.getItem("slate.native") === "1" ? "composition" : "web"
  );
  const [rendererRestartNotice, setRendererRestartNotice] = useState(false);

  useEffect(() => {
    if (settingsActive) {
      setVisitedScopes(previous => previous.includes(videoScope) ? previous : [...previous, videoScope]);
    }
  }, [settingsActive, videoScope]);

  useEffect(() => {
    let cancelled = false;
    void getRendererPreference().then(value => {
      if (!cancelled) setRendererPreferenceState(value);
    });
    return () => { cancelled = true; };
  }, []);
  const [appsResult, setAppsResult] = useState<{
    serial: string;
    entries: DeviceAppEntry[] | null;
    error: string | null;
  } | null>(null);
  const currentApps = appsResult?.serial === realSerial ? appsResult : null;
  const deviceApps = currentApps?.entries ?? null;
  const appsError = currentApps?.error ?? null;
  const appsRequest = useRef(0);
  const [appBusy, setAppBusy] = useState<string | null>(null);
  const [apkPath, setApkPath] = useState("");
  const [virtualization, setVirtualization] = useState<string | null>(null);
  const [virtualizationBusy, setVirtualizationBusy] = useState(false);
  const [approvals, setApprovals] = useState<ApprovalRequest[]>([]);
  const [approvalEnabled, setApprovalEnabledState] = useState(false);
  const [toolsOpen, setToolsOpen] = useState(false);
  const [bridge, setBridge] = useState<BridgePathView | null>(null);
  const [snapshot, setSnapshot] = useState<AccessibilitySnapshotView | null>(null);
  const [snapshotBusy, setSnapshotBusy] = useState(false);
  const [logView, setLogView] = useState<DeviceLogView | null>(null);
  const [logFilter, setLogFilter] = useState("");
  const [logBusy, setLogBusy] = useState(false);
  const [crashOnly, setCrashOnly] = useState(false);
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
    if (!mcpActive) return;
    let cancelled = false;
    readTools().then(value => {
      if (!cancelled) setTools(value);
    });
    readBridgePath().then(value => {
      if (!cancelled) setBridge(value);
    });
    return () => { cancelled = true; };
  }, [mcpActive]);

  useEffect(() => {
    setDeviceInfo(null);
    if (!infoActive || !realSerial) return;
    let cancelled = false;
    void readDeviceInfo(realSerial).then(info => {
      if (!cancelled) setDeviceInfo(info);
    }).catch(() => { /* Device may have disconnected while opening this tab. */ });
    return () => { cancelled = true; };
  }, [infoActive, realSerial]);

  useEffect(() => {
    if (!appsActive || !realSerial || currentApps) return;
    const request = ++appsRequest.current;
    let cancelled = false;
    const isCurrent = () => !cancelled && request === appsRequest.current && selectedSerial.current === realSerial;
    void listDeviceAppsDetailed(realSerial, NATIVE_SCRCPY_SERVER).then(
      apps => {
        if (isCurrent()) setAppsResult({ serial: realSerial, entries: apps, error: null });
      },
      error => {
        if (isCurrent()) setAppsResult({ serial: realSerial, entries: null, error: String(error) });
      }
    );
    return () => {
      cancelled = true;
    };
  }, [appsActive, realSerial, currentApps]);

  useEffect(() => {
    if (!mcpActive) return;
    let cancelled = false;
    let timer = 0;
    const refresh = async () => {
      await Promise.allSettled([pendingApprovals().then(value => {
        if (!cancelled) setApprovals(value);
      }), readApprovalEnabled().then(value => {
        if (!cancelled) setApprovalEnabledState(value);
      })]);
      if (!cancelled) timer = window.setTimeout(refresh, 3000);
    };
    void refresh();
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [mcpActive]);

  useEffect(() => {
    let cancelled = false;
    readMcpEnabled().then(value => {
      if (!cancelled && typeof value === "boolean") dispatch({ type: "mcp", value });
    });
    return () => { cancelled = true; };
  }, []);

  const feedback = (value: string) => dispatch({ type: "feedback", value });
  const pushEvent = (name: string, detail: string, time = "刚完成") =>
    dispatch({ type: "push-event", value: { name, detail, time } });

  const handleAccessibility = async () => {
    if (!realSerial || snapshotBusy) {
      if (!realSerial) feedback("可访问性快照需要真实设备");
      return;
    }
    setSnapshotBusy(true);
    try {
      const value = await captureAccessibility(realSerial);
      setSnapshot(value);
      feedback(`可访问性快照 · ${value.nodes.length} 节点 · gen ${value.generation}`);
    } catch (error) {
      feedback(`快照失败 · ${String(error)}`);
    } finally {
      setSnapshotBusy(false);
    }
  };

  const handleLaunch = async (packageName: string) => {
    if (!realSerial || appBusy) return;
    setAppBusy(packageName);
    try {
      const target = await resolveApp(realSerial, packageName);
      if (!target.launchable || !target.component) {
        feedback(`无法启动 ${packageName} · ${target.reason ?? "没有可启动的 Activity"}`);
        return;
      }
      await launchApp(realSerial, packageName);
      pushEvent("launch_app", packageName);
      feedback(`已启动 ${target.component}`);
    } catch (error) {
      feedback(`启动失败 · ${String(error)}`);
    } finally {
      setAppBusy(null);
    }
  };

  const handleStop = async (packageName: string) => {
    if (!realSerial || appBusy) return;
    setAppBusy(packageName);
    try {
      await stopApp(realSerial, packageName);
      pushEvent("stop_app", packageName);
      feedback(`已结束 ${packageName}`);
    } catch (error) {
      feedback(`结束失败 · ${String(error)}`);
    } finally {
      setAppBusy(null);
    }
  };

  const handleUninstall = async (packageName: string) => {
    if (!realSerial || appBusy) return;
    if (!window.confirm(`确认卸载 ${packageName}？此操作不可撤销。`)) return;
    setAppBusy(packageName);
    try {
      await uninstallApp(realSerial, packageName);
      pushEvent("uninstall_app", packageName);
      feedback(`已卸载 ${packageName}`);
      setAppsResult(previous => previous?.serial === realSerial && previous.entries
        ? { ...previous, entries: previous.entries.filter(entry => entry.package !== packageName) } : previous);
    } catch (error) {
      feedback(`卸载失败 · ${String(error)}`);
    } finally {
      setAppBusy(null);
    }
  };

  const refreshApps = async (quiet = false) => {
    if (!realSerial || selectedSerial.current !== realSerial) return;
    const request = ++appsRequest.current;
    const isCurrent = () => request === appsRequest.current && selectedSerial.current === realSerial;
    try {
      const apps = await listDeviceAppsDetailed(realSerial, NATIVE_SCRCPY_SERVER);
      if (!isCurrent()) return;
      setAppsResult({ serial: realSerial, entries: apps, error: null });
      if (!quiet) feedback(`应用列表已刷新 · ${apps.length} 个第三方应用`);
    } catch (error) {
      if (isCurrent()) setAppsResult({ serial: realSerial, entries: null, error: String(error) });
    }
  };

  const handleInstall = async () => {
    if (!realSerial || appBusy) return;
    if (!apkPath.trim()) {
      feedback("请先输入本机 APK 绝对路径");
      return;
    }
    setAppBusy("install");
    try {
      await installApp(realSerial, apkPath.trim());
      pushEvent("install_app", apkPath.trim());
      feedback(`已安装 ${apkPath.trim()}`);
      setApkPath("");
      await refreshApps(true);
    } catch (error) {
      feedback(`安装失败 · ${String(error)}`);
    } finally {
      setAppBusy(null);
    }
  };

  const handleCheckVirtualization = async () => {
    setVirtualizationBusy(true);
    try {
      const virt = await virtualizationStatus();
      setVirtualization(virt);
      feedback(`虚拟化 ${virt}`);
    } catch (error) {
      feedback(`检测虚拟化失败 · ${String(error)}`);
    } finally {
      setVirtualizationBusy(false);
    }
  };

  // Real bridge binary next to the running executable; the placeholder only
  // shows in preview environments without Tauri.
  const bridgeCommand = bridge?.path
    ?? (state.platform === "mac"
      ? "/Applications/Device Console.app/Contents/MacOS/device-console-mcp-bridge"
      : "C:\\Program Files\\DeviceConsole\\device-console-mcp-bridge.exe");
  const config = state.agent === "Claude Code"
    ? `claude mcp add device-console -- ${JSON.stringify(bridgeCommand)}`
    : state.agent === "Codex"
      ? `codex mcp add device-console -- ${JSON.stringify(bridgeCommand)}`
      : JSON.stringify({ mcpServers: { "device-console": { command: bridgeCommand, args: [] } } }, null, 2);

  const infoRow = (key: string, value: string) => (
    <div className="dc-row" key={key}>
      <span>{key}</span>
      <span className="dc-value">{value}</span>
    </div>
  );

  const settingsPane = () => (
    <>
    <div className="dc-group">
      <div className="dc-row">
        <label htmlFor="dc-renderer">投屏模式</label>
        <select
          id="dc-renderer"
          value={rendererPreference}
          onChange={event => {
            const next = event.target.value as RendererPreference;
            setRendererPreferenceState(next);
            void setRendererPreference(next);
            setRendererRestartNotice(true);
          }}
        >
          <option value="web">Web 模式（WebCodecs）</option>
          <option value="composition">原生合成（DirectComposition）</option>
        </select>
      </div>
      {rendererRestartNotice && (
        <div className="dc-row">
          <span className="dc-hint">切换后需重启应用生效（合成树只能在启动时建立）</span>
        </div>
      )}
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
          <h3>设备 · ADB</h3>
          <div className="dc-group">
            {infoRow("序列号", realSerial)}
            {infoRow("型号", deviceInfo?.model ?? "未读取")}
            {infoRow("Android", deviceInfo?.release ?? "未读取")}
            {infoRow("API", deviceInfo?.apiLevel ?? "未读取")}
            {infoRow("ABI", deviceInfo?.abi ?? "未读取")}
            {infoRow("密度", deviceInfo?.density ?? "未读取")}
            {infoRow(
              "分辨率",
              deviceInfo?.width && deviceInfo?.height
                ? `${deviceInfo.width} × ${deviceInfo.height}`
                : "未读取"
            )}
            {infoRow(
              "电量",
              deviceInfo && deviceInfo.batteryLevel !== null ? `${deviceInfo.batteryLevel}%` : "未读取"
            )}
            {infoRow("方向", deviceInfo?.rotation ?? "未读取")}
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
    if (appsError) {
      return (
        <div className="dc-empty">
          <span aria-hidden="true">!</span>
          <span>读取应用列表失败</span>
          <span className="dc-runtime">{appsError}</span>
          <button type="button" className="dc-small-button" onClick={() => void refreshApps()}>重试</button>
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
    return (
      <>
        <div className="dc-pane-toolbar">
          <span>第三方应用 · {deviceApps.length} 个</span>
          <button
            type="button"
            className="dc-round"
            aria-label="刷新应用列表"
            title="刷新应用列表"
            onClick={() => void refreshApps()}
          >
            <Icon name="rotate" size={14} />
          </button>
        </div>
        <div className="dc-group">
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
              disabled={appBusy !== null || !apkPath.trim()}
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
        ) : (
          <div className="dc-app-list">
            {deviceApps.map(app => {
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
                      disabled={appBusy !== null || !app.launchable}
                      title={app.launchable ? undefined : "该应用没有可启动的入口"}
                      onClick={() => void handleLaunch(app.package)}
                    >启动</button>
                    <button
                      type="button"
                      className="dc-small-button"
                      disabled={appBusy !== null}
                      onClick={() => void handleStop(app.package)}
                    >结束</button>
                    <button
                      type="button"
                      className="dc-small-button danger"
                      disabled={appBusy !== null}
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
    if (!realSerial || logBusy) {
      if (!realSerial) feedback("设备日志需要真实设备");
      return;
    }
    setLogBusy(true);
    try {
      const view = await readDeviceLogs(realSerial, logFilter, 300);
      setLogView(view);
      feedback(view.crashCount > 0
        ? `本窗口发现 ${view.crashCount} 条崩溃线索`
        : "本窗口未采集到崩溃线索 · 不代表设备没有崩溃");
    } catch (error) {
      feedback(`读取日志失败 · ${String(error)}`);
    } finally {
      setLogBusy(false);
    }
  };

  const crashesPane = () => (
    <>
      {!realSerial && (
        <div className="dc-empty">
          <span aria-hidden="true">◌</span>
          <span>设备日志需要真实设备连接</span>
          <span className="dc-runtime">在左侧选择一台已连接设备</span>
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
            <div className="dc-row">
              <label htmlFor="dc-log-filter">过滤标签</label>
              <input
                id="dc-log-filter"
                value={logFilter}
                placeholder="如 AndroidRuntime，可留空"
                onChange={event => setLogFilter(event.target.value)}
                onKeyDown={event => {
                  if (event.key === "Enter" && !logBusy) void handleReadLogs();
                }}
              />
            </div>
            <div className="dc-row">
              <label htmlFor="dc-crash-only">仅看崩溃线索</label>
              <input
                id="dc-crash-only"
                type="checkbox"
                checked={crashOnly}
                onChange={event => setCrashOnly(event.target.checked)}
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
                {logView.source} · {logView.lines.length} 行 · 崩溃线索 {logView.crashCount}
                {logView.truncated ? " · 已截断" : ""}
                {logView.crashCount === 0 ? " · 本窗口未采集到 ≠ 没有崩溃" : ""}
              </div>
              <div className="dc-log-preview">
                {logView.lines
                  .filter(line => !crashOnly || line.crashSource)
                  .map((line, index) => (
                    <div key={index} className={`dc-log-row${line.crashSource ? " crash" : ""}`} title={line.text}>
                      {line.crashSource && <strong>{line.crashSource} </strong>}{line.text}
                    </div>
                  ))}
                {crashOnly && logView.crashCount === 0 && (
                  <div className="dc-log-row">本窗口没有崩溃线索</div>
                )}
              </div>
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

  const copyConfig = () => {
    const writer = navigator.clipboard?.writeText;
    if (writer) {
      writer(config).then(
        () => feedback(bridge?.exists ? "已复制配置 · 含真实 bridge 路径" : "已复制配置 · 请确认 bridge 路径"),
        () => feedback("请选中配置文本后复制")
      );
    } else {
      feedback("请选中配置文本后复制");
    }
  };

  const mcpPane = () => (
    <>
      <div className="dc-group">
        <div className="dc-row">
          <span>
            <strong className="dc-icon-label"><Icon name="mcp" size={13} />MCP Server</strong>
            <small className="dc-runtime">{state.mcpEnabled ? "本地 MCP 已启用 · Agent 可经 bridge 调用工具" : "已关闭 · 所有 IPC 工具调用被拒绝"}</small>
          </span>
          <button
            type="button"
            role="switch"
            aria-checked={state.mcpEnabled}
            className={`dc-switch${state.mcpEnabled ? " on" : ""}`}
            onClick={() => {
              const next = !state.mcpEnabled;
              dispatch({ type: "mcp", value: next });
              void writeMcpEnabled(next);
            }}
          >
            <span className="dc-switch-knob" />
            <span className="dc-switch-label">{state.mcpEnabled ? "开" : "关"}</span>
          </button>
        </div>
      </div>
      <h3>MCP 功能</h3>
      <div className="dc-group">
        <div className="dc-row">
          <span>
            <strong>审批开关</strong>
            <small className="dc-runtime">开＝风险审批 · 关＝全不审批（信任模式）</small>
          </span>
          <button
            type="button"
            role="switch"
            aria-checked={approvalEnabled}
            className={`dc-switch${approvalEnabled ? " on" : ""}`}
            onClick={() => {
              const next = !approvalEnabled;
              setApprovalEnabledState(next);
              void setApprovalEnabled(next).catch(() => {});
            }}
          >
            <span className="dc-switch-knob" />
            <span className="dc-switch-label">{approvalEnabled ? "开" : "关"}</span>
          </button>
        </div>
        <div className="dc-row">
          <span>
            <strong>{tools ? `${tools.tools.length} 个工具` : "工具清单"}</strong>
            <small className="dc-runtime">Manifest v{tools?.version ?? "—"} · slate_ 前缀</small>
          </span>
          <button type="button" className="dc-small-button" onClick={() => setToolsOpen(true)}>查看全部</button>
        </div>
        <div className="dc-row">
          <span>
            <strong>导出诊断</strong>
            <small className="dc-runtime">脱敏快照 · 仅在你点击时生成 · 无遥测</small>
          </span>
          <button
            type="button"
            className="dc-small-button"
            onClick={() => {
              void exportDiagnostics()
                .then(view => feedback(`诊断已导出 · ${view.bytes}B · 脱敏 ${view.redactions} 处 · ${view.path}`))
                .catch(error => feedback(`导出失败 · ${String(error)}`));
            }}
          >
            导出
          </button>
        </div>
        {approvals.length > 0 && (
          <div>
            <div className="dc-activity-title"><span>待审批（{approvals.length}）</span></div>
            {approvals.map(request => (
              <div key={request.requestId} className="dc-row">
                <span>
                  <strong>{request.tool}</strong>
                  <small className="dc-runtime"> · {request.scope} · {request.device || "未知设备"} · {request.argumentDigest.slice(0, 12)} · 至 {new Date(request.expiresAt * 1000).toLocaleTimeString()}</small>
                </span>
                <span className="dc-app-actions">
                  <button type="button" className="dc-small-button primary" onClick={() => void approveRequest(request.requestId).then(() => pendingApprovals().then(setApprovals))}>批准</button>
                  <button type="button" className="dc-small-button danger" onClick={() => void denyRequest(request.requestId).then(() => pendingApprovals().then(setApprovals))}>拒绝</button>
                </span>
              </div>
            ))}
          </div>
        )}
      </div>
      {toolsOpen && (
        <div className="dc-modal" role="dialog" aria-modal="true" onClick={() => setToolsOpen(false)}>
          <div className="dc-modal-card" onClick={event => event.stopPropagation()}>
            <div className="dc-modal-head">
              <span>MCP 工具（{tools?.tools.length ?? 0}）</span>
              <button type="button" className="dc-small-button" onClick={() => setToolsOpen(false)}>关闭</button>
            </div>
            <div className="dc-modal-body">
              {tools
                ? tools.tools.map(tool => (
                    <div key={tool.name} className="dc-tool-item">
                      <div className="dc-tool-head">
                        <span className="dc-tool-name">{tool.name}</span>
                        <span className="dc-tool-scope">{tool.scope}</span>
                      </div>
                      <div className="dc-tool-desc">{tool.description}</div>
                    </div>
                  ))
                : <div className="dc-runtime">未获取 · 预览环境未运行 Tauri 命令</div>}
            </div>
          </div>
        </div>
      )}
      <h3>连接 Agent</h3>
      <div className="dc-group">
        <div className="dc-agent-tabs">
          {(["Claude Code", "Codex", "手动配置"] as AgentKind[]).map(agent => (
            <button key={agent} type="button" aria-pressed={state.agent === agent} onClick={() => dispatch({ type: "agent", value: agent })}>{agent}</button>
          ))}
        </div>
        <pre><code>{config}</code></pre>
        <div className="dc-runtime dc-bridge-hint">
          {bridge
            ? bridge.exists
              ? `bridge：${bridge.path}`
              : `bridge 未找到：${bridge.path} · 需先构建 device-console-mcp-bridge`
            : "bridge 路径读取中…（预览环境显示占位路径）"}
        </div>
        <div className="dc-runtime dc-bridge-hint">
          {state.agent === "Claude Code"
            ? "终端执行上面一行即可注册；项目级配置见「手动配置」标签页"
            : state.agent === "Codex"
              ? state.platform === "mac"
                ? "终端执行上面一行即写入用户级 config.toml；手动合并见 ~/.codex/config.toml，重启 Codex 生效"
                : "终端执行上面一行即写入用户级 config.toml；手动合并见 %USERPROFILE%\\.codex\\config.toml，重启 Codex 生效"
              : "合并到 Agent 的 mcpServers；使用期间保持 Device Console 运行"}
        </div>
        <div className="dc-config-foot">
          <span>添加到 {state.agent} 配置</span>
          <button type="button" className="dc-small-button" onClick={copyConfig}>复制</button>
        </div>
      </div>
      <div className="dc-activity-title">
        <span>活动</span>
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

  return (
    <aside className="dc-inspector" aria-label="设备 Inspector">
      <div className="dc-tabs-wrap">
        <div className="dc-tabs" role="tablist" aria-label="Inspector 页面">
          {TABS.map(tab => (
            <button
              key={tab.id}
              id={`inspector-tab-${tab.id}`}
              className="dc-tab"
              type="button"
              role="tab"
              aria-selected={state.tab === tab.id}
              aria-controls={`pane-${tab.id}`}
              aria-label={tab.label}
              title={tab.label}
              onClick={() => dispatch({ type: "tab", value: tab.id })}
            >
              <Icon name={tab.icon} />
            </button>
          ))}
        </div>
      </div>

      {TABS.map(tab => (
        <section
          key={tab.id}
          id={`pane-${tab.id}`}
          className="dc-pane"
          role="tabpanel"
          aria-labelledby={`inspector-tab-${tab.id}`}
          hidden={!visible || state.tab !== tab.id}
        >
          {(visible && state.tab === tab.id || tab.id === "settings" && visitedScopes.length > 0)
            ? panes[tab.id]()
            : null}
        </section>
      ))}
    </aside>
  );
}
