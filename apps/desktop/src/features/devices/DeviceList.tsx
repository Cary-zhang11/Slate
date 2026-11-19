import type { Dispatch } from "react";
import {
  DEVICE_GROUPS,
  DEVICES,
  type ConsoleAction,
  type ConsoleState,
  type DeviceKey
} from "../../consoleState";

interface Props {
  state: ConsoleState;
  dispatch: Dispatch<ConsoleAction>;
}

export function DeviceList({ state, dispatch }: Props) {
  const groups = DEVICE_GROUPS[state.platform];

  const deviceButton = (key: DeviceKey) => {
    const device = DEVICES[key];
    return (
      <button
        key={key}
        type="button"
        className="dc-device"
        data-device={key}
        aria-pressed={state.deviceKey === key}
        onClick={() => dispatch({ type: "device", value: key })}
      >
        <span className="dc-device-symbol">
          <span aria-hidden="true">{device.icon}</span>
          <i className="dc-led" aria-hidden="true" />
        </span>
        <span className="dc-device-id">
          <strong>{device.name}</strong>
          <small>{device.transport}</small>
        </span>
        <span className="dc-device-version">{device.version}</span>
      </button>
    );
  };

  return (
    <aside className="dc-sidebar" aria-label="设备列表">
      <div className="dc-side-head">
        <button
          type="button"
          className="dc-round"
          aria-label="添加设备"
          title="添加设备"
          onClick={() => dispatch({ type: "feedback", value: "连接设备：USB 真机 / 无线配对 / 新建模拟器 · 演示入口" })}
        >
          +
        </button>
        <button
          type="button"
          className="dc-round"
          aria-label="折叠设备列表"
          title="折叠设备列表"
          onClick={() => dispatch({ type: "toggle-side" })}
        >
          ◧
        </button>
      </div>

      <div className="dc-device-group">
        <div className="dc-group-label">设备</div>
        {groups.physical.map(deviceButton)}
      </div>
      <div className="dc-device-group">
        <div className="dc-group-label">模拟器</div>
        {groups.simulators.map(deviceButton)}
      </div>

      <div className="dc-side-bottom">
        <button
          type="button"
          onClick={() => dispatch({ type: "feedback", value: "连接诊断：检查工具链、设备授权和连接状态 · 演示" })}
        >
          <span aria-hidden="true">◉</span>
          连接诊断
        </button>
      </div>
    </aside>
  );
}
