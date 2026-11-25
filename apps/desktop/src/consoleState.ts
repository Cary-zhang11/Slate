import type { RendererMode } from "./hooks/useMedia";
import type { IconName } from "./components/Icon";

export type HostPreview = "windows" | "mac";
export type DeviceKey = "android" | "avd" | "iphone" | "simulator" | "ipad";
export type InspectorTab =
  | "settings"
  | "info"
  | "apps"
  | "crashes"
  | "projects"
  | "mcp";
export type Appearance = "浅色" | "深色" | "跟随系统";
export type AgentKind = "Claude Code" | "Codex" | "手动配置";

export interface DeviceInfo {
  name: string;
  os: string;
  model: string;
  manufacturer: string;
  version: string;
  transport: string;
  size: string;
  engine: string;
  mirror: string;
  codec: string;
  app: string;
  bundleId: string;
  icon: IconName;
}

export interface ActivityEvent {
  name: string;
  detail: string;
  time: string;
}

export interface ConsoleState {
  platform: HostPreview;
  deviceKey: DeviceKey;
  tab: InspectorTab;
  sideHidden: boolean;
  inspectorHidden: boolean;
  appearance: Appearance;
  scale: number;
  motion: boolean;
  contrast: boolean;
  zoom: number;
  rotated: boolean;
  recording: boolean;
  appName: string;
  mcpEnabled: boolean;
  agent: AgentKind;
  buildPhase: number;
  building: boolean;
  rendererMode: RendererMode;
  events: ActivityEvent[];
  feedback: string;
}

export interface TabDefinition {
  id: InspectorTab;
  icon: IconName;
  label: string;
}

export const DEVICES: Record<DeviceKey, DeviceInfo> = {
  android: {
    name: "Pixel 9 Pro",
    os: "Android 16",
    model: "Google Pixel 9 Pro",
    manufacturer: "Google",
    version: "16",
    transport: "USB",
    size: "1080 × 2400",
    engine: "Android · ADB",
    mirror: "scrcpy over USB",
    codec: "H.264",
    app: "Sample Android",
    bundleId: "com.example.android",
    icon: "phone"
  },
  avd: {
    name: "Pixel 8 API 35",
    os: "Android 15",
    model: "Pixel 8 · Virtual device",
    manufacturer: "Android Emulator",
    version: "35",
    transport: "本机模拟器",
    size: "1080 × 2400",
    engine: "Android · ADB",
    mirror: "scrcpy · Emulator",
    codec: "H.264",
    app: "Sample Android",
    bundleId: "com.example.android",
    icon: "monitor"
  },
  iphone: {
    name: "iPhone",
    os: "iOS · 示例设备",
    model: "iPhone · Physical device",
    manufacturer: "Apple",
    version: "iOS",
    transport: "USB",
    size: "设备原生分辨率",
    engine: "iOS · Native",
    mirror: "原生媒体适配器",
    codec: "HEVC",
    app: "Sample iOS",
    bundleId: "com.example.ios",
    icon: "phone"
  },
  simulator: {
    name: "iPhone Simulator",
    os: "iOS Simulator",
    model: "iPhone · Simulator",
    manufacturer: "Apple",
    version: "SIM",
    transport: "本机模拟器",
    size: "模拟器原生分辨率",
    engine: "CoreSimulator",
    mirror: "Simulator display",
    codec: "Native surface",
    app: "Sample iOS",
    bundleId: "com.example.ios",
    icon: "monitor"
  },
  ipad: {
    name: "iPad Simulator",
    os: "iPadOS Simulator",
    model: "iPad · Simulator",
    manufacturer: "Apple",
    version: "SIM",
    transport: "本机模拟器",
    size: "模拟器原生分辨率",
    engine: "CoreSimulator",
    mirror: "Simulator display",
    codec: "Native surface",
    app: "Sample iOS",
    bundleId: "com.example.ios",
    icon: "tablet"
  }
};

export const TABS: TabDefinition[] = [
  { id: "settings", icon: "settings", label: "设置" },
  { id: "info", icon: "info", label: "设备信息" },
  { id: "apps", icon: "apps", label: "应用" },
  { id: "crashes", icon: "crash", label: "崩溃报告" },
  { id: "projects", icon: "build", label: "项目构建" },
  { id: "mcp", icon: "mcp", label: "MCP" }
];

export const DEVICE_GROUPS: Record<HostPreview, { physical: DeviceKey[]; simulators: DeviceKey[] }> = {
  windows: { physical: ["android"], simulators: ["avd"] },
  mac: { physical: ["android", "iphone"], simulators: ["avd", "simulator", "ipad"] }
};

export const APP_ROWS: Array<{ name: string; bundleId: string; icon: string; ios: string }> = [
  { name: "好物日常", bundleId: "com.example.daily", icon: "购", ios: "com.example.daily.ios" },
  { name: "开发测试应用", bundleId: "com.example.android", icon: "用", ios: "com.example.ios" },
  { name: "浏览器", bundleId: "com.android.chrome", icon: "网", ios: "com.apple.mobilesafari" },
  { name: "系统设置", bundleId: "com.android.settings", icon: "设", ios: "com.apple.Preferences" }
];

export const initialState: ConsoleState = {
  platform: "windows",
  deviceKey: "android",
  tab: "mcp",
  sideHidden: false,
  inspectorHidden: false,
  appearance: "浅色",
  scale: 100,
  motion: false,
  contrast: false,
  zoom: 1,
  rotated: false,
  recording: false,
  appName: "好物日常",
  mcpEnabled: true,
  agent: "Codex",
  buildPhase: 0,
  building: false,
  rendererMode: "nativePrimary",
  events: [
    { name: "batch_commands", detail: "tap, wait, take_screenshot", time: "4.8 s" },
    { name: "take_screenshot", detail: "当前设备 · 截图预览", time: "240 ms" },
    { name: "list_devices", detail: "演示设备列表", time: "108 ms" }
  ],
  feedback: "样式与交互演示 · 未连接真实设备"
};

export type ConsoleAction =
  | { type: "platform"; value: HostPreview }
  | { type: "device"; value: DeviceKey }
  | { type: "tab"; value: InspectorTab }
  | { type: "toggle-side" }
  | { type: "toggle-inspector" }
  | { type: "settings"; patch: Partial<ConsoleState> }
  | { type: "zoom"; value: "in" | "out" | "fit" }
  | { type: "rotate" }
  | { type: "capture" }
  | { type: "record" }
  | { type: "launch-app"; value: string }
  | { type: "mcp"; value: boolean }
  | { type: "agent"; value: AgentKind }
  | { type: "clear-events" }
  | { type: "build-start" }
  | { type: "build-tick" }
  | { type: "feedback"; value: string };

function addEvent(state: ConsoleState, event: ActivityEvent, feedback?: string): ConsoleState {
  return {
    ...state,
    events: [event, ...state.events].slice(0, 5),
    feedback: feedback ?? state.feedback
  };
}

export function consoleReducer(state: ConsoleState, action: ConsoleAction): ConsoleState {
  switch (action.type) {
    case "platform": {
      const groups = DEVICE_GROUPS[action.value];
      const allowed = [...groups.physical, ...groups.simulators];
      const deviceKey = allowed.includes(state.deviceKey) ? state.deviceKey : "android";
      return {
        ...state,
        platform: action.value,
        deviceKey,
        buildPhase: 0,
        building: false,
        feedback:
          action.value === "mac"
            ? "macOS 预览 · 包含 Android 与 iOS 真机 / 模拟器"
            : "Windows 预览 · Android 真机与模拟器"
      };
    }
    case "device":
      return {
        ...state,
        deviceKey: action.value,
        appName: "好物日常",
        buildPhase: 0,
        building: false,
        feedback: `已选择 ${DEVICES[action.value].name} · 演示设备`
      };
    case "tab":
      return { ...state, tab: action.value, inspectorHidden: false };
    case "toggle-side":
      return { ...state, sideHidden: !state.sideHidden };
    case "toggle-inspector":
      return { ...state, inspectorHidden: !state.inspectorHidden };
    case "settings":
      return { ...state, ...action.patch, feedback: "设备设置已更新 · 仅为前端预览" };
    case "zoom": {
      const zoom =
        action.value === "fit"
          ? 1
          : Math.max(0.7, Math.min(1.1, state.zoom + (action.value === "in" ? 0.1 : -0.1)));
      return { ...state, zoom };
    }
    case "rotate":
      return { ...state, rotated: !state.rotated, feedback: "已切换镜像方向 · 演示" };
    case "capture":
      return addEvent(
        state,
        { name: "take_screenshot", detail: `${DEVICES[state.deviceKey].name} · 截图预览`, time: "240 ms" },
        "已演示截图 · 原型不会保存真实设备文件"
      );
    case "record":
      return {
        ...state,
        recording: !state.recording,
        feedback: state.recording
          ? "录制演示已停止 · 不会生成视频文件"
          : "正在演示录制 · 再次点击停止"
      };
    case "launch-app":
      return addEvent(
        { ...state, appName: action.value },
        { name: "launch_app", detail: `${action.value} · ${DEVICES[state.deviceKey].name}`, time: "演示" },
        `已演示启动「${action.value}」`
      );
    case "mcp":
      return {
        ...state,
        mcpEnabled: action.value,
        feedback: action.value ? "已启用 MCP · Agent 可经 bridge 调用工具" : "已关闭 MCP · 所有 IPC 工具调用被拒绝"
      };
    case "agent":
      return { ...state, agent: action.value };
    case "clear-events":
      return { ...state, events: [], feedback: "活动记录已清除" };
    case "build-start":
      return {
        ...state,
        building: true,
        buildPhase: 0,
        feedback: "仅演示 Build & Run · 不执行真实构建脚本"
      };
    case "build-tick": {
      if (!state.building) return state;
      const buildPhase = state.buildPhase + 1;
      if (buildPhase >= 4) {
        return addEvent(
          { ...state, buildPhase, building: false },
          { name: "build_and_run", detail: `${DEVICES[state.deviceKey].app} · 流程演示完成`, time: "演示" },
          `构建流程演示完成 · 目标 ${DEVICES[state.deviceKey].name}`
        );
      }
      return { ...state, buildPhase };
    }
    case "feedback":
      return { ...state, feedback: action.value };
    default:
      return state;
  }
}
