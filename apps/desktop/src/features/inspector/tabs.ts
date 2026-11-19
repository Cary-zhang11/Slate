export type InspectorTab =
  | "settings"
  | "device"
  | "apps"
  | "crashes"
  | "projects"
  | "mcp";

export interface TabDefinition {
  id: InspectorTab;
  icon: string;
  label: string;
}

export const INSPECTOR_TABS: TabDefinition[] = [
  { id: "settings", icon: "设", label: "设置" },
  { id: "device", icon: "信", label: "设备信息" },
  { id: "apps", icon: "用", label: "应用" },
  { id: "crashes", icon: "崩", label: "崩溃报告" },
  { id: "projects", icon: "构", label: "项目构建" },
  { id: "mcp", icon: "MCP", label: "MCP" }
];

export const EMPTY_COPY: Record<InspectorTab, string> = {
  settings: "连接设备后可配置镜像、输入与诊断选项。",
  device: "尚未读取设备信息；真实设备连接后显示能力状态。",
  apps: "应用列表将在设备会话就绪后加载。",
  crashes: "尚未采集崩溃线索；未采集不等于没有崩溃。",
  projects: "添加受信任项目后可解析 Gradle 或 Xcode 构建任务。",
  mcp: "本地 MCP 服务默认关闭；开启后仅对当前用户授权。"
};
