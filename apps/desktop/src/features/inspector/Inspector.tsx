import { useEffect, useState, type Dispatch, type ReactElement } from "react";
import {
  APP_ROWS,
  DEVICES,
  TABS,
  type AgentKind,
  type Appearance,
  type ConsoleAction,
  type ConsoleState,
  type InspectorTab
} from "../../consoleState";
import { readCapabilities, type CapabilityView } from "../../hooks/useCapabilities";
import { listDevices, readDeviceInfo, type DeviceInfoView } from "../../hooks/useDevices";
import { readTools, type ToolManifestView } from "../../hooks/useTools";
import { Icon } from "../../components/Icon";

interface Props {
  state: ConsoleState;
  dispatch: Dispatch<ConsoleAction>;
}

export function Inspector({ state, dispatch }: Props) {
  const [capabilities, setCapabilities] = useState<CapabilityView[]>([]);
  const [tools, setTools] = useState<ToolManifestView | null>(null);
  const [realSerial, setRealSerial] = useState<string | null>(null);
  const [deviceInfo, setDeviceInfo] = useState<DeviceInfoView | null>(null);

  useEffect(() => {
    let cancelled = false;
    readCapabilities().then(value => {
      if (!cancelled) setCapabilities(value);
    });
    readTools().then(value => {
      if (!cancelled) setTools(value);
    });
    listDevices().then(devices => {
      if (cancelled) return;
      const usable = devices.find(device => device.usable);
      if (!usable) return;
      setRealSerial(usable.serial);
      return readDeviceInfo(usable.serial).then(info => {
        if (!cancelled) setDeviceInfo(info);
      });
    });
    return () => {
      cancelled = true;
    };
  }, []);

  const device = DEVICES[state.deviceKey];
  const isIos = !["android", "avd"].includes(state.deviceKey);
  const feedback = (value: string) => dispatch({ type: "feedback", value });
  const command = state.platform === "mac"
    ? "/Applications/Device Console.app/Contents/MacOS/device-console-mcp"
    : "C:\\Apps\\DeviceConsole\\device-console-mcp.exe";
  const config = state.agent === "Codex"
    ? `[mcp_servers.device-console]\ncommand = ${JSON.stringify(command)}\nargs = []`
    : JSON.stringify({ mcpServers: { "device-console": { command, args: [] } } }, null, 2);

  const infoRow = (key: string, value: string) => (
    <div className="dc-row" key={key}>
      <span>{key}</span>
      <span className="dc-value">{value}</span>
    </div>
  );

  const settingsPane = () => (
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
  );

  const infoPane = () => (
    <>
      <h3>设备</h3>
      <div className="dc-group">
        {infoRow("名称", device.name)}
        {infoRow("型号", device.model)}
        {infoRow("系统", device.os)}
        {infoRow("制造商", device.manufacturer)}
        {infoRow("连接", device.transport)}
        {infoRow("显示", device.size)}
      </div>
      {deviceInfo && (
        <>
          <h3>真实设备 · ADB</h3>
          <div className="dc-group">
            {infoRow("序列号", realSerial ?? "未知")}
            {infoRow("型号", deviceInfo.model ?? "未读取")}
            {infoRow("Android", deviceInfo.release ?? "未读取")}
            {infoRow("API", deviceInfo.apiLevel ?? "未读取")}
            {infoRow("ABI", deviceInfo.abi ?? "未读取")}
            {infoRow("密度", deviceInfo.density ?? "未读取")}
            {infoRow(
              "分辨率",
              deviceInfo.width && deviceInfo.height
                ? `${deviceInfo.width} × ${deviceInfo.height}`
                : "未读取"
            )}
          </div>
        </>
      )}
      <h3>会话</h3>
      <div className="dc-group">
        {infoRow("引擎", device.engine)}
        {infoRow("镜像", device.mirror)}
        {infoRow("编码", device.codec)}
        {infoRow("输入", "未连接 · 演示")}
        {infoRow("状态", "演示")}
      </div>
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
      <div className="dc-group">
        <div className="dc-row">
          <button type="button" className="dc-small-button" onClick={() => feedback(`已演示重新连接 ${device.name} · 未连接真实设备`)}>重新连接</button>
          <button type="button" className="dc-link" onClick={() => feedback(`${device.name}：无线配对与连接入口 · 演示`)}>无线连接</button>
        </div>
      </div>
    </>
  );

  const appsPane = () => (
    <div className="dc-app-list">
      {APP_ROWS.map(app => {
        const bundleId = isIos ? app.ios : app.bundleId;
        return (
          <button key={bundleId} type="button" className="dc-app-row" onClick={() => dispatch({ type: "launch-app", value: app.name })}>
            <span className="dc-app-tile" aria-hidden="true">{app.icon}</span>
            <span><strong>{app.name}</strong><small>{bundleId}</small></span>
          </button>
        );
      })}
    </div>
  );

  const crashesPane = () => (
    <div className="dc-empty">
      <span aria-hidden="true">◌</span>
      <span>暂无崩溃报告</span>
      <button type="button" className="dc-link" onClick={() => feedback("设备日志入口 · 真实日志将按设备和应用过滤")}>查看设备日志</button>
    </div>
  );

  const projectsPane = () => (
    <>
      <h3>项目</h3>
      <div className="dc-group">
        <div className="dc-row"><span className="dc-key">{device.app}</span><span className="dc-value">{isIos ? "Xcode" : "Gradle"}</span></div>
        <div className="dc-project-path">{state.platform === "mac" ? "~/Projects/" : "D:\\Projects\\"}{isIos ? "Sample-iOS" : "Sample-Android"}</div>
        <div className="dc-project-fields">
          <label>{isIos ? "Scheme" : "模块"}<select defaultValue={isIos ? "Sample-iOS" : ":app"}><option>{isIos ? "Sample-iOS" : ":app"}</option>{isIos ? null : <option>:demo</option>}</select></label>
          <label>配置<select defaultValue="Debug"><option>Debug</option><option>Release</option></select></label>
        </div>
      </div>
      <p className="dc-build-note">运行目标：{device.name}。首次执行需要信任项目；此处仅演示构建流程。</p>
      <button type="button" className="dc-small-button primary" disabled={state.building} onClick={() => dispatch({ type: "build-start" })}>
        {state.building ? "正在演示…" : "Build & Run"}
      </button>
      <ol className="dc-build-steps">
        {["信任项目与检查工具链", "构建应用", "安装至当前设备", "启动并连接镜像"].map((label, index) => (
          <li key={label} className={index < state.buildPhase ? "done" : ""}><span aria-hidden="true">{index < state.buildPhase ? "✓" : "○"}</span>{label}</li>
        ))}
      </ol>
      <button type="button" className="dc-link" onClick={() => feedback("添加本地项目文件夹入口 · 原型不会读取你的文件")}>添加项目文件夹</button>
    </>
  );

  const copyConfig = () => {
    const writer = navigator.clipboard?.writeText;
    if (writer) {
      writer(config).then(
        () => feedback("已复制示例配置 · 路径仅为演示"),
        () => feedback("请选中配置文本后复制 · 示例路径需替换")
      );
    } else {
      feedback("请选中配置文本后复制 · 示例路径需替换");
    }
  };

  const mcpPane = () => (
    <>
      <div className="dc-group">
        <div className="dc-compact-title">
          <label htmlFor="dc-mcp-enabled">MCP Server</label>
          <input id="dc-mcp-enabled" type="checkbox" checked={state.mcpEnabled} onChange={event => dispatch({ type: "mcp", value: event.target.checked })} />
        </div>
        <div className="dc-server-status">
          <i className={state.mcpEnabled ? "dc-led" : "dc-led muted"} aria-hidden="true" />
          <span>{state.mcpEnabled ? "本地 MCP 已启用 · 演示状态" : "已关闭 · Agent 无法操作设备"}</span>
        </div>
      </div>
      <h3>工具清单</h3>
      <div className="dc-group">
        {tools
          ? [
              infoRow(`Manifest v${tools.version}`, `${tools.tools.length} 个工具`),
              ...tools.tools.map(tool => infoRow(tool.name, tool.scope))
            ]
          : infoRow("工具清单", "未获取 · 预览环境未运行 Tauri 命令")}
      </div>
      <h3>连接 Agent</h3>
      <div className="dc-group">
        <div className="dc-agent-tabs">
          {(["Claude Code", "Codex", "手动配置"] as AgentKind[]).map(agent => (
            <button key={agent} type="button" aria-pressed={state.agent === agent} onClick={() => dispatch({ type: "agent", value: agent })}>{agent}</button>
          ))}
        </div>
        <pre><code>{config}</code></pre>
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
          aria-label={tab.label}
          hidden={state.tab !== tab.id}
        >
          {panes[tab.id]()}
        </section>
      ))}
    </aside>
  );
}
