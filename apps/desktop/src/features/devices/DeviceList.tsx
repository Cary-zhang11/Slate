import { useEffect, useState, type Dispatch, type MouseEvent } from "react";
import type { ConsoleAction, ConsoleState } from "../../consoleState";
import { listDevices, type DiscoveredDeviceView } from "../../hooks/useDevices";
import { listAvds, startAvd, type AvdInfo } from "../../hooks/useAvd";
import { Icon } from "../../components/Icon";

interface Props {
  state: ConsoleState;
  dispatch: Dispatch<ConsoleAction>;
  onResizeStart: (event: MouseEvent<HTMLDivElement>) => void;
}

export function DeviceList({ state, dispatch, onResizeStart }: Props) {
  const [devices, setDevices] = useState<DiscoveredDeviceView[]>([]);
  const [avds, setAvds] = useState<AvdInfo[]>([]);
  const [discoveryError, setDiscoveryError] = useState<string>("");
  const [refreshing, setRefreshing] = useState(false);
  const [avdBusy, setAvdBusy] = useState<string | null>(null);

  const refresh = async (silent = true) => {
    if (!silent) setRefreshing(true);
    try {
      const [found, foundAvds] = await Promise.all([
        listDevices(),
        listAvds().catch(() => [] as AvdInfo[])
      ]);
      setDevices(found);
      setAvds(foundAvds);
      setDiscoveryError("");
    } catch (error) {
      setDiscoveryError(String(error));
    } finally {
      setRefreshing(false);
    }
  };

  // 初次加载 + 定时刷新，设备插拔/模拟器启停自动反映。
  useEffect(() => {
    void refresh(false);
    const timer = window.setInterval(() => void refresh(true), 5000);
    return () => window.clearInterval(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // 保证始终有一个选中项：优先当前选中，其次首个可用设备。
  useEffect(() => {
    const usable = devices.filter(device => device.usable);
    if (usable.length === 0) {
      if (state.selectedSerial !== null) dispatch({ type: "select-device", value: null });
      return;
    }
    const stillThere = usable.some(device => device.serial === state.selectedSerial);
    if (!stillThere) dispatch({ type: "select-device", value: usable[0].serial });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [devices]);

  const handleStartAvd = async (name: string) => {
    if (avdBusy) return;
    setAvdBusy(name);
    try {
      const result = await startAvd(name);
      dispatch({ type: "feedback", value: result.reason ?? `已启动模拟器 ${name}` });
    } catch (error) {
      dispatch({ type: "feedback", value: `启动模拟器失败 · ${String(error)}` });
    } finally {
      setAvdBusy(null);
      // 模拟器启动需要时间，稍后刷新让 adb 枚举到新实例。
      window.setTimeout(() => void refresh(true), 2500);
    }
  };

  const usableCount = devices.filter(device => device.usable).length;

  return (
    <aside className="dc-sidebar" aria-label="设备列表">
      <div className="dc-side-head">
        <div className="dc-side-title">
          <strong>设备</strong>
          <small>{devices.length > 0 ? `${usableCount}/${devices.length} 可用` : "未发现设备"}</small>
        </div>
        <div className="dc-side-actions">
          <button
            type="button"
            className="dc-round"
            aria-label="刷新设备列表"
            title="刷新设备列表"
            onClick={() => void refresh(false)}
          >
            <Icon name="rotate" size={15} />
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
      </div>

      <div className="dc-side-scroll">
        <div className="dc-device-group">
          <div className="dc-group-label">已连接设备</div>
          {devices.length === 0 ? (
            <div className="dc-empty-list">
              <span className="dc-empty-hint">
                {discoveryError ? `发现失败 · ${discoveryError}` : "未发现 ADB 设备"}
              </span>
              <small>请连接 USB 真机并授权调试，或在下方启动模拟器</small>
            </div>
          ) : (
            devices.map(device => (
              <button
                key={device.serial}
                type="button"
                className="dc-device"
                aria-pressed={state.selectedSerial === device.serial}
                onClick={() => dispatch({ type: "select-device", value: device.serial })}
              >
                <span className="dc-device-symbol">
                  <Icon name="phone" />
                  <i className={`dc-led${device.usable ? "" : " muted"}`} aria-hidden="true" />
                </span>
                <span className="dc-device-id">
                  <strong>{device.serial}</strong>
                  <small>{device.state}</small>
                </span>
                <span className={`dc-device-version${device.usable ? "" : " muted"}`}>
                  {device.usable ? "可用" : "受限"}
                </span>
              </button>
            ))
          )}
        </div>

        <div className="dc-device-group">
          <div className="dc-group-label">模拟器（AVD）</div>
          {avds.length === 0 ? (
            <div className="dc-empty-list">
              <span className="dc-empty-hint">未发现已安装的 AVD</span>
              <small>用 Android SDK 创建虚拟设备后出现在这里</small>
            </div>
          ) : (
            avds.map(avd => (
              <div key={avd.name} className="dc-device dc-device-avd">
                <span className="dc-device-symbol">
                  <Icon name="monitor" />
                </span>
                <span className="dc-device-id">
                  <strong>{avd.name}</strong>
                  <small>{avd.ownedByUs ? "本产品启动 · 运行中" : "本机虚拟设备"}</small>
                </span>
                <button
                  type="button"
                  className="dc-small-button"
                  disabled={avdBusy !== null}
                  onClick={() => void handleStartAvd(avd.name)}
                >
                  {avdBusy === avd.name ? "启动中…" : "启动"}
                </button>
              </div>
            ))
          )}
        </div>
      </div>

      <div className="dc-side-bottom">
        <button
          type="button"
          onClick={() =>
            dispatch({
              type: "feedback",
              value: "连接诊断：请确认 adb 可用、设备已授权 USB 调试，再点上方刷新"
            })
          }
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
