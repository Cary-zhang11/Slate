import { useEffect, useMemo, useState } from "react";
import { McpPanel } from "../mcp/McpPanel";
import { ProjectsPanel } from "../projects/ProjectsPanel";
import { readFeatureStatus, type FeatureStatus } from "../../hooks/useFeatureStatus";
import { EMPTY_COPY, INSPECTOR_TABS, type InspectorTab } from "./tabs";

const FALLBACK: FeatureStatus = {
  mcpEnabled: false,
  trustedProjects: 0,
  activeSessions: 0
};

export function Inspector() {
  const [activeTab, setActiveTab] = useState<InspectorTab>("settings");
  const [features, setFeatures] = useState<FeatureStatus>(FALLBACK);
  const active = useMemo(
    () => INSPECTOR_TABS.find(tab => tab.id === activeTab) ?? INSPECTOR_TABS[0],
    [activeTab]
  );

  useEffect(() => {
    let cancelled = false;
    readFeatureStatus().then(value => {
      if (!cancelled) setFeatures(value);
    });
    return () => {
      cancelled = true;
    };
  }, []);

  return (
    <aside className="panel inspector-panel" aria-label="Inspector">
      <div className="inspector-rail" role="tablist" aria-label="Inspector 导航">
        {INSPECTOR_TABS.map(tab => (
          <button
            key={tab.id}
            type="button"
            role="tab"
            aria-selected={tab.id === activeTab}
            className={tab.id === activeTab ? "rail-button active" : "rail-button"}
            onClick={() => setActiveTab(tab.id)}
            title={tab.label}
          >
            <span className="rail-icon" aria-hidden="true">{tab.icon}</span>
            <span className="rail-label">{tab.label}</span>
          </button>
        ))}
      </div>

      <div className="inspector-content" role="tabpanel">
        <div className="panel-heading">
          <h2>{active.label}</h2>
          <span className="state-chip">占位状态</span>
        </div>

        {active.id === "projects" ? (
          <ProjectsPanel />
        ) : active.id === "mcp" ? (
          <McpPanel />
        ) : (
          <div className="empty-state">
            <div className="empty-state-line" />
            <p>{EMPTY_COPY[active.id]}</p>
          </div>
        )}

        <div className="inspector-facts">
          <div><span>活动会话</span><strong>{features.activeSessions}</strong></div>
          <div><span>受信任项目</span><strong>{features.trustedProjects}</strong></div>
          <div><span>MCP 服务</span><strong>{features.mcpEnabled ? "已开启" : "关闭"}</strong></div>
          <div><span>诊断导出</span><strong>不可用</strong></div>
        </div>
      </div>
    </aside>
  );
}
