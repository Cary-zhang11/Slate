import { useEffect, useState, type Dispatch, type MouseEvent } from "react";
import {
  DEVICE_GROUPS,
  DEVICES,
  type ConsoleAction,
  type ConsoleState,
  type DeviceKey
} from "../../consoleState";
import { listDevices, type DiscoveredDeviceView } from "../../hooks/useDevices";
import { Icon } from "../../components/Icon";

interface Props {
  state: ConsoleState;
  dispatch: Dispatch<ConsoleAction>;
  onResizeStart: (event: MouseEvent<HTMLDivElement>) => void;
}

export function DeviceList({ state, dispatch, onResizeStart }: Props) {
  const groups = DEVICE_GROUPS[state.platform];
  const [devices, setDevices] = useState<DiscoveredDeviceView[]>([]);
  const [discoveryError, setDiscoveryError] = useState<string>("");

  const refreshDevices = () => {
    listDevices()
      .then(value => {
        setDevices(value);
        setDiscoveryError("");
      })
      .catch(error => setDiscoveryError(String(error)));
  };

  useEffect(() => {
    refreshDevices();
  }, []);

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
          <Icon name={device.icon} />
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
          <Icon name="sidebar" />
        </button>
      </div>

      <div className="dc-device-group">
        <div className="dc-group-label">已连接设备 · 真实</div>
        {devices.length === 0 ? (
          <div className="dc-device-id">
            <small>{discoveryError || "未发现 ADB 设备"}</small>
          </div>
        ) : (
          devices.map(device => (
            <button key={device.serial} type="button" className="dc-device" data-device-real="true">
              <span className="dc-device-symbol">
                <Icon name="phone" />
                <i className={`dc-led${device.usable ? "" : " muted"}`} aria-hidden="true" />
              </span>
              <span className="dc-device-id">
                <strong>{device.serial}</strong>
                <small>{device.state}</small>
              </span>
              <span className="dc-device-version">{device.usable ? "可用" : "受限"}</span>
            </button>
          ))
        )}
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
          <Icon name="diagnostic" />
          连接诊断
        </button>
      </div>

      <div
        className="dc-side-resizer"
        role="separator"
        aria-orientation="vertical"
        aria-label="调整设备列表宽度"
        onMouseDown={onResizeStart}
      />
    </aside>
  );
}
