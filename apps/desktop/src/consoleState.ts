import type { RendererMode } from "./hooks/useMedia";
import type { IconName } from "./components/Icon";

export type HostPreview = "windows" | "mac";
/** 界面模式：完整三栏 / 精简（仅投屏 + 右侧竖排操作栏）。 */
export type ViewMode = "full" | "compact";
export type InspectorTab =
  | "settings"
  | "info"
  | "apps"
  | "crashes"
  | "projects"
  | "mcp";
export type Appearance = "浅色" | "深色" | "跟随系统";
export type AgentKind = "Claude Code" | "Codex" | "手动配置";

export interface ActivityEvent {
  name: string;
  detail: string;
  time: string;
}

export interface ConsoleState {
  platform: HostPreview;
  /** Serial of the real ADB device currently selected, or null when none. */
  selectedSerial: string | null;
  tab: InspectorTab;
  sideHidden: boolean;
  inspectorHidden: boolean;
  /** 精简模式下右侧竖排操作栏是否收起（默认收起，点边缘把手展开）。 */
  compactRailHidden: boolean;
  viewMode: ViewMode;
  /** 投屏视频流的真实宽高比（native-video-opened 到达后由 MirrorPanel 写入）。
   *  与设备物理分辨率可能不同（scrcpy 会裁导航栏等）；精简模式窗口适配优先使用，
   *  否则窗口宽度按错误比例计算，画面上下留出黑边。 */
  videoAspect: number | null;
  appearance: Appearance;
  scale: number;
  motion: boolean;
  contrast: boolean;
  zoom: number;
  rotated: boolean;
  recording: boolean;
  mcpEnabled: boolean;
  agent: AgentKind;
  rendererMode: RendererMode;
  events: ActivityEvent[];
  feedback: string;
}

export interface TabDefinition {
  id: InspectorTab;
  icon: IconName;
  label: string;
}

export const TABS: TabDefinition[] = [
  { id: "settings", icon: "settings", label: "设置" },
  { id: "info", icon: "info", label: "设备信息" },
  { id: "apps", icon: "apps", label: "应用" },
  { id: "crashes", icon: "crash", label: "崩溃报告" },
  { id: "mcp", icon: "mcp", label: "MCP" }
];

export const initialState: ConsoleState = {
  platform: "windows",
  selectedSerial: null,
  tab: "mcp",
  sideHidden: false,
  inspectorHidden: false,
  compactRailHidden: true,
  viewMode: "full",
  videoAspect: null,
  appearance: "浅色",
  scale: 100,
  motion: false,
  contrast: false,
  zoom: 1,
  rotated: false,
  recording: false,
  mcpEnabled: true,
  agent: "Codex",
  rendererMode: "nativePrimary",
  events: [],
  feedback: "未连接设备 · 连接 USB 真机或启动模拟器"
};

export type ConsoleAction =
  | { type: "platform"; value: HostPreview }
  | { type: "select-device"; value: string | null }
  | { type: "tab"; value: InspectorTab }
  | { type: "toggle-side" }
  | { type: "toggle-inspector" }
  | { type: "toggle-view" }
  | { type: "toggle-compact-rail" }
  | { type: "video-aspect"; value: number | null }
  | { type: "settings"; patch: Partial<ConsoleState> }
  | { type: "zoom"; value: "in" | "out" | "fit" }
  | { type: "rotate" }
  | { type: "record" }
  | { type: "mcp"; value: boolean }
  | { type: "agent"; value: AgentKind }
  | { type: "push-event"; value: ActivityEvent }
  | { type: "clear-events" }
  | { type: "feedback"; value: string };

function addEvent(state: ConsoleState, event: ActivityEvent, feedback?: string): ConsoleState {
  return {
    ...state,
    events: [event, ...state.events].slice(0, 8),
    feedback: feedback ?? state.feedback
  };
}

export function consoleReducer(state: ConsoleState, action: ConsoleAction): ConsoleState {
  switch (action.type) {
    case "platform":
      return {
        ...state,
        platform: action.value,
        feedback:
          action.value === "mac"
            ? "已切换为 macOS 外观 · 实际能力以当前系统为准"
            : "已切换为 Windows 外观 · 实际能力以当前系统为准"
      };
    case "select-device":
      return {
        ...state,
        selectedSerial: action.value,
        feedback: action.value ? `已选择设备 ${action.value}` : "已取消设备选择"
      };
    case "tab":
      return { ...state, tab: action.value, inspectorHidden: false };
    case "toggle-side":
      return { ...state, sideHidden: !state.sideHidden };
    case "toggle-inspector":
      return { ...state, inspectorHidden: !state.inspectorHidden };
    case "toggle-view":
      return {
        ...state,
        viewMode: state.viewMode === "full" ? "compact" : "full",
        feedback: state.viewMode === "full" ? "已切换到精简模式" : "已切换到完整模式"
      };
    case "toggle-compact-rail":
      return {
        ...state,
        compactRailHidden: !state.compactRailHidden,
        feedback: state.compactRailHidden ? "已展开操作栏" : "已收起操作栏"
      };
    case "video-aspect":
      // 宽高比未变化时不产生新状态，避免触发依赖它的窗口适配 effect。
      if (state.videoAspect === action.value) return state;
      return { ...state, videoAspect: action.value };
    case "settings":
      return { ...state, ...action.patch, feedback: "设置已更新" };
    case "zoom": {
      const zoom =
        action.value === "fit"
          ? 1
          : Math.max(0.7, Math.min(1.1, state.zoom + (action.value === "in" ? 0.1 : -0.1)));
      return { ...state, zoom };
    }
    case "rotate":
      return { ...state, rotated: !state.rotated, feedback: "已切换镜像方向" };
    case "record":
      return {
        ...state,
        recording: !state.recording,
        feedback: state.recording ? "录制已停止" : "正在录制 · 再次点击停止"
      };
    case "mcp":
      return {
        ...state,
        mcpEnabled: action.value,
        feedback: action.value ? "已启用 MCP · Agent 可经 bridge 调用工具" : "已关闭 MCP · 所有 IPC 工具调用被拒绝"
      };
    case "agent":
      return { ...state, agent: action.value };
    case "push-event":
      return addEvent(state, action.value);
    case "clear-events":
      return { ...state, events: [], feedback: "活动记录已清除" };
    case "feedback":
      return { ...state, feedback: action.value };
    default:
      return state;
  }
}
