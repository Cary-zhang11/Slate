import { useCallback, useEffect, useId, useMemo, useRef, useState } from "react";
import type { AgentKind } from "../../consoleState";
import {
  approveRequest, denyRequest, pendingApprovals, runMcpSelfTest, setApprovalEnabled, useMcpStatus,
  type ApprovalCard, type McpSelfTest, type McpStatus
} from "../../hooks/useApprovals";
import {
  exportDiagnostics, readBridgePath, readTools, writeMcpEnabled, type BridgePathView, type ToolManifestView
} from "../../hooks/useTools";
import { setVideoPopupCovered } from "../../hooks/useMedia";
import "./mcp.css";

export interface McpPanelProps {
  active: boolean;
  selectedSerial: string | null;
  agent: AgentKind;
  onAgentChange: (agent: AgentKind) => void;
  onFeedback: (message: string) => void;
  /** Pass the Inspector's badge snapshot to share a single subscription. */
  status?: McpStatus | null;
}

const agents: AgentKind[] = ["Claude Code", "Codex", "手动配置"];
const time = (seconds: number) => new Date(seconds * 1000).toLocaleTimeString();
const ipcText: Record<McpSelfTest["ipc"], string> = {
  passed: "本机 IPC 通过", disabled: "MCP 已关闭", failed: "本机 IPC 未通过"
};
const screenshotText: Record<McpSelfTest["screenshot"], string> = {
  passed: "设备截图通过", failed: "设备截图未通过",
  noTarget: "未选择设备 · 已跳过截图", skipped: "已跳过设备截图"
};

function agentConfig(agent: AgentKind, path: string): string {
  if (agent === "手动配置") {
    return JSON.stringify({ mcpServers: { "device-console": { command: path, args: [] } } }, null, 2);
  }
  const quoted = `'${path.replace(/'/g, path.toLowerCase().endsWith(".exe") ? "''" : "'\\''")}'`;
  return `${agent === "Claude Code" ? "claude" : "codex"} mcp add device-console -- ${quoted}`;
}

function ToolCatalog({ manifest, onFeedback }: { manifest: ToolManifestView | null; onFeedback: (message: string) => void }) {
  const dialog = useRef<HTMLDialogElement>(null);
  const title = useId();
  const [open, setOpen] = useState(false);
  const [opening, setOpening] = useState(false);
  const covered = useRef(false);

  const uncoverVideo = useCallback(() => {
    if (!covered.current) return;
    covered.current = false;
    void setVideoPopupCovered(false).catch(() => {});
  }, []);
  useEffect(() => uncoverVideo, [uncoverVideo]);

  const dismiss = () => {
    dialog.current?.close();
    setOpen(false);
    uncoverVideo();
  };

  return <>
    <div className="dc-row">
      <span><strong>工具清单</strong>
        {manifest && <small className="dc-runtime">{manifest.tools.length} 项 · Manifest v{manifest.version}</small>}
      </span>
      <button type="button" className="dc-small-button" aria-haspopup="dialog" aria-disabled={opening}
        onClick={event => {
          if (!dialog.current || covered.current) return;
          const trigger = event.currentTarget;
          covered.current = true;
          setOpening(true);
          void setVideoPopupCovered(true).then(() => {
            if (!covered.current || !dialog.current) return;
            trigger.focus();
            dialog.current.showModal();
            setOpen(true);
          }).catch(() => {
            if (!covered.current) return;
            uncoverVideo();
            onFeedback("未能打开工具清单 · 请重试");
          }).finally(() => {
            if (dialog.current) setOpening(false);
          });
        }}>{opening ? "打开中…" : "查看全部"}</button>
    </div>
    <dialog ref={dialog} className="dc-mcp-tools-dialog" aria-labelledby={title}
      onKeyDown={event => event.stopPropagation()}
      onCancel={event => {
        event.preventDefault();
        dismiss();
      }}>
      <div className="dc-mcp-tools-card">
        <div className="dc-mcp-tools-header">
          <h2 id={title}>MCP 工具清单</h2>
          <button type="button" className="dc-small-button" onClick={dismiss}>关闭</button>
        </div>
        {open && <div className="dc-mcp-tools-list" role="region" aria-label="工具列表" tabIndex={0}>
          {manifest?.tools.length ? manifest.tools.map(tool => <div key={tool.name} className="dc-mcp-tool">
            <div className="dc-mcp-tool-head"><code>{tool.name}</code><span>{tool.scope}</span></div>
            <div className="dc-mcp-tool-desc">{tool.description}</div>
          </div>) : <p className="dc-runtime">{manifest ? "暂无工具。" : "未读取到工具清单。"}</p>}
        </div>}
      </div>
    </dialog>
  </>;
}

export function McpPanel({ active, selectedSerial, agent, onAgentChange, onFeedback, status: sharedStatus }: McpPanelProps) {
  const localStatus = useMcpStatus(active && sharedStatus === undefined);
  const status = sharedStatus === undefined ? localStatus : sharedStatus;
  const pendingCount = status?.pendingCount ?? 0;
  const pendingRevision = status?.pendingRevision;
  const target = useMemo(() => ({ serial: selectedSerial, enabled: status?.mcpEnabled }), [selectedSerial, status?.mcpEnabled]);
  const [bridge, setBridge] = useState<BridgePathView | null | undefined>();
  const [tools, setTools] = useState<ToolManifestView | null>(null);
  const [cards, setCards] = useState<{ revision: number; target: typeof target; requests: ApprovalCard[] }>();
  const [queueError, setQueueError] = useState(false);
  const [busy, setBusy] = useState(false);
  const [selfTestBusy, setSelfTestBusy] = useState(false);
  const [probe, setProbe] = useState<{
    target: typeof target; result: McpSelfTest | null;
  }>();

  useEffect(() => {
    if (!active) return;
    let cancelled = false;
    void readBridgePath().then(value => { if (!cancelled) setBridge(value); });
    void readTools().then(value => { if (!cancelled) setTools(value); });
    return () => { cancelled = true; };
  }, [active]);

  useEffect(() => {
    if (!active || !pendingCount || pendingRevision === undefined) return;
    let cancelled = false;
    void pendingApprovals(target.serial).then(
      requests => {
        if (!cancelled) {
          setCards({ revision: pendingRevision, target, requests });
          setQueueError(false);
        }
      },
      () => { if (!cancelled) setQueueError(true); }
    );
    return () => { cancelled = true; };
  }, [active, pendingCount, pendingRevision, target]);

  if (!active) return null;
  const config = bridge?.exists ? agentConfig(agent, bridge.path) : null;
  const currentProbe = probe?.target === target ? probe : null;
  const visibleCards = pendingCount && cards?.revision === pendingRevision && cards?.target === target ? cards.requests : undefined;

  const perform = async (action: () => Promise<unknown>, failure: string, success?: string) => {
    if (busy) return;
    setBusy(true);
    try {
      await action();
      if (success) onFeedback(success);
    } catch {
      onFeedback(failure);
    } finally {
      setBusy(false);
    }
  };

  const selfTest = async () => {
    if (selfTestBusy) return;
    setSelfTestBusy(true);
    setProbe(undefined);
    try {
      setProbe({ target, result: await runMcpSelfTest(target.serial) });
    } catch {
      setProbe({ target, result: null });
    } finally {
      setSelfTestBusy(false);
    }
  };

  return <div className="dc-mcp-panel">
    <h3>MCP 连接</h3>
    <div className="dc-group">
      <div className="dc-row">
        <span><strong>MCP Server</strong><small className="dc-runtime">
          {!status ? "状态不可用" : status.mcpEnabled ? "已启用 · 允许 Agent 通过本机 IPC 请求工具" : "已关闭 · 拒绝所有 IPC 工具调用"}
        </small></span>
        <button type="button" role="switch" aria-label="MCP Server" aria-checked={status?.mcpEnabled ?? false}
          className={`dc-switch${status?.mcpEnabled ? " on" : ""}`} disabled={!status || busy} onClick={() => {
            if (!status) return;
            void perform(async () => {
              if (await writeMcpEnabled(!status.mcpEnabled) === null) throw new Error();
            }, "未能更改 MCP 开关");
          }}>
          <span className="dc-switch-knob" /><span className="dc-switch-label">{status?.mcpEnabled ? "开" : "关"}</span>
        </button>
      </div>
      <div className="dc-row">
        <span><strong>{bridge?.exists ? "已找到 Bridge" : bridge ? "未找到 Bridge" : bridge === null ? "Bridge 状态不可用" : "正在检查 Bridge…"}</strong>
          {bridge && <code className="dc-runtime dc-mcp-path">{bridge.path}</code>}
          {bridge && !bridge.exists && <small className="dc-runtime">请安装或构建随应用发布的 Bridge。</small>}
        </span>
      </div>
      <div className="dc-row">
        <span><strong>本机自检</strong><small className="dc-runtime">验证 Slate 本机通信；已选设备时再验证截图读取。不操作设备、不保存或复制截图，不验证外部 Agent 的连接配置。</small></span>
        <button type="button" className="dc-small-button" disabled={selfTestBusy}
          onClick={() => void selfTest()}>{selfTestBusy ? "自检中…" : "运行只读自检"}</button>
      </div>
      <div role="status" className="dc-mcp-result">
        {currentProbe && (currentProbe.result
          ? `${ipcText[currentProbe.result.ipc]} · ${screenshotText[currentProbe.result.screenshot]}`
          : "自检未完成 · 本机连接不可用、繁忙或已超时")}
      </div>
      <div className="dc-row">
        <small className="dc-runtime">
          {!status ? "Agent 请求状态不可用" : status.lastAgentRequestAt === null ? "尚未收到 Agent 工具请求"
            : `最近 Agent 工具请求：${new Date(status.lastAgentRequestAt * 1000).toLocaleString()} · 不代表执行成功或仍在线`}
        </small>
      </div>
    </div>

    <h3>风险审批</h3>
    <div className="dc-group">
      <div className="dc-row">
        <span><strong>审批开关</strong><small className="dc-runtime">开＝风险审批 · 关＝信任模式，不提示审批</small></span>
        <button type="button" role="switch" aria-label="风险审批" aria-checked={status?.approvalEnabled ?? false}
          className={`dc-switch${status?.approvalEnabled ? " on" : ""}`} disabled={!status || busy}
          onClick={() => status && void perform(() => setApprovalEnabled(!status.approvalEnabled), "未能更改审批开关")}>
          <span className="dc-switch-knob" /><span className="dc-switch-label">{status?.approvalEnabled ? "开" : "关"}</span>
        </button>
      </div>
      {pendingCount === 0 ? <div className="dc-row"><small className="dc-runtime">{status ? "暂无待审批请求" : "审批状态不可用"}</small></div>
        : <div className="dc-mcp-cards">
          <strong>待审批（{pendingCount}）</strong>
          {!visibleCards?.length && <small className="dc-runtime">{queueError ? "未能读取审批详情" : "正在读取审批…"}</small>}
          {visibleCards?.map(request => <article className="dc-mcp-card" key={request.requestId}>
            <strong>{request.summary}</strong>
            <small className="dc-runtime">{request.tool} · {request.scope} · {time(request.expiresAt)} 到期</small>
            <small className="dc-runtime">请求 <code>{request.requestId}</code></small>
            <small className="dc-runtime">{request.matchesSelection === true ? "目标：当前选中设备"
              : request.matchesSelection === false ? "目标：不是当前选中设备" : "未选择设备，无法对照请求目标"}</small>
            <small className="dc-runtime">仅批准你预期的请求。批准后需由 Agent 重试。</small>
            <div className="dc-app-actions">
              <button type="button" className="dc-small-button primary" disabled={busy}
                onClick={() => void perform(() => approveRequest(request.requestId), "未能批准 · 请求可能已过期", "已批准 · 等待 Agent 重试")}>批准</button>
              <button type="button" className="dc-small-button danger" disabled={busy}
                onClick={() => void perform(() => denyRequest(request.requestId), "未能拒绝 · 请求可能已过期", "已拒绝")}>拒绝</button>
            </div>
          </article>)}
        </div>}
    </div>

    <h3>连接 Agent</h3>
    <div className="dc-group">
      <div className="dc-agent-tabs">
        {agents.map(item => <button key={item} type="button" aria-pressed={agent === item}
          onClick={() => onAgentChange(item)}>{item}</button>)}
      </div>
      {config ? <>
        <pre><code>{config}</code></pre>
        <div className="dc-config-foot">
          <span>{agent === "手动配置" ? "合并到 Agent 的 MCP 配置" : "在 PowerShell 或 POSIX 终端注册"}</span>
          <button type="button" className="dc-small-button" onClick={() => {
            void (async () => {
              try {
                await navigator.clipboard.writeText(config);
                onFeedback("已复制 Bridge 配置");
              } catch { onFeedback("请选中配置文本后复制"); }
            })();
          }}>复制</button>
        </div>
      </> : <div className="dc-row"><small className="dc-runtime">找到 Bridge 后才会显示真实路径的配置。</small></div>}
    </div>
    <div className="dc-group">
      <ToolCatalog manifest={tools} onFeedback={onFeedback} />
      <div className="dc-row">
        <span><strong>导出诊断</strong><small className="dc-runtime">按需生成脱敏快照 · 无遥测</small></span>
        <button type="button" className="dc-small-button" disabled={busy} onClick={() => {
          void perform(async () => {
            const view = await exportDiagnostics();
            onFeedback(`诊断已导出 · ${view.bytes}B · 脱敏 ${view.redactions} 处 · ${view.path}`);
          }, "未能导出诊断");
        }}>导出</button>
      </div>
    </div>
  </div>;
}
