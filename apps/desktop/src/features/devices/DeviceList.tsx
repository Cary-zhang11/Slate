import { useEffect, useRef, useState, type Dispatch, type MouseEvent } from "react";
import type { ConsoleAction, ConsoleState } from "../../consoleState";
import { listDevices, type DiscoveredDeviceView } from "../../hooks/useDevices";
import { listAvds, startAvd, stopAvd, stopEmulator, type AvdInfo } from "../../hooks/useAvd";
import { Icon } from "../../components/Icon";
import { deviceTransport, repairHintForState } from "./transport";

interface Props {
  state: ConsoleState;
  dispatch: Dispatch<ConsoleAction>;
  onResizeStart: (event: MouseEvent<HTMLDivElement>) => void;
}

/** adb 中模拟器实例的序列号前缀。 */
const isEmulatorSerial = (serial: string) => serial.startsWith("emulator-");

export function DeviceList({ state, dispatch, onResizeStart }: Props) {
  const [devices, setDevices] = useState<DiscoveredDeviceView[]>([]);
  const [avds, setAvds] = useState<AvdInfo[]>([]);
  const [discoveryError, setDiscoveryError] = useState<string>("");
  const [refreshing, setRefreshing] = useState(false);
  const [avdBusy, setAvdBusy] = useState<string | null>(null);
  const bootWatch = useRef<{ name: string; deadline: number } | null>(null);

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
    const timer = window.setInterval(() => void refresh(true), 3000);
    return () => window.clearInterval(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // 选中保护：仅在「未选中」或「选中项已从列表消失」时才改选，绝不覆盖用户手动选择。
  useEffect(() => {
    if (devices.length === 0) {
      if (state.selectedSerial !== null) dispatch({ type: "select-device", value: null });
      return;
    }
    const stillThere = devices.some(device => device.serial === state.selectedSerial);
    if (stillThere) return;
    const usable = devices.find(device => device.usable);
    dispatch({ type: "select-device", value: (usable ?? devices[0]).serial });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [devices]);

  // 模拟器启动守望：等待 adb 枚举到新的 emulator-* 实例并自动选中它。
  useEffect(() => {
    const watch = bootWatch.current;
    if (!watch) return;
    if (Date.now() > watch.deadline) {
      bootWatch.current = null;
      setAvdBusy(null);
      dispatch({
        type: "feedback",
        value: `模拟器 ${watch.name} 尚未上线 · 首次冷启动较慢，可稍后点刷新重试`
      });
      return;
    }
    const online = devices.find(device => isEmulatorSerial(device.serial) && device.usable);
    if (online) {
      bootWatch.current = null;
      setAvdBusy(null);
      dispatch({ type: "select-device", value: online.serial });
      dispatch({ type: "feedback", value: `模拟器已上线 · ${online.serial} · 已自动选中，点投屏即可在窗口内查看` });
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [devices]);

  const handleStartAvd = async (name: string) => {
    if (avdBusy) return;
    setAvdBusy(name);
    try {
      const result = await startAvd(name);
      // 无窗口后台启动：画面经 adb 投屏内嵌显示。启动守望等它进入 adb 设备列表后自动选中。
      bootWatch.current = { name, deadline: Date.now() + 90_000 };
      dispatch({
        type: "feedback",
        value: result.reason ?? `已后台启动模拟器 ${name}（无独立窗口）· 等待上线后自动选中…`
      });
    } catch (error) {
      setAvdBusy(null);
      dispatch({ type: "feedback", value: `启动模拟器失败 · ${String(error)}` });
    }
  };

  const handleStopAvd = async (name: string) => {
    if (avdBusy) return;
    setAvdBusy(name);
    try {
      await stopAvd(name);
      dispatch({ type: "feedback", value: `已停止模拟器 ${name}` });
    } catch (error) {
      dispatch({ type: "feedback", value: `停止模拟器失败 · ${String(error)}` });
    } finally {
      setAvdBusy(null);
      void refresh(true);
    }
  };

  // 关闭已连接列表里的模拟器：不论是谁启动的（外部工具/命令行也行），
  // 走 adb emu kill 让它自己退出。模拟器要先优雅关闭，实测约 17 秒，
  // 期间按钮置忙，「正在关闭」的提示先显示出来。
  const handleStopEmulator = async (serial: string) => {
    if (avdBusy) return;
    setAvdBusy(serial);
    try {
      dispatch({ type: "feedback", value: `正在关闭模拟器 ${serial} …` });
      // 后端返回即代表实例已从 adb 消失，不用再慢慢等。
      await stopEmulator(serial);
      dispatch({ type: "feedback", value: `已关闭模拟器 ${serial}` });
    } catch (error) {
      // 到点还没退：模拟器可能卡死，或仍处于冷启动、控制台端口还没就绪。
      // 注意与 USB 授权无关——实测 unauthorized 状态下 emu kill 照样生效。
      const reason = String(error);
      dispatch({
        type: "feedback",
        value: reason.includes("did not exit")
          ? `关闭模拟器未生效 · ${serial} 无响应（可能仍在启动或已卡死，可稍后重试）`
          : `关闭模拟器失败 · ${reason}`
      });
    } finally {
      setAvdBusy(null);
      void refresh(true);
    }
  };

  // 点击运行中的 AVD：选中对应的 emulator-* 设备。
  const handleSelectAvd = (avd: AvdInfo) => {
    const online = devices.filter(device => isEmulatorSerial(device.serial));
    if (online.length === 0) return;
    const target = online.find(device => device.usable) ?? online[0];
    dispatch({ type: "select-device", value: target.serial });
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
            <span className={refreshing ? "dc-spin" : undefined} style={{ display: "inline-flex" }}>
              <Icon name="rotate" size={15} />
            </span>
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
              <div key={device.serial} className="dc-device-row">
                <button
                  type="button"
                  className="dc-device"
                  aria-pressed={state.selectedSerial === device.serial}
                  onClick={() => dispatch({ type: "select-device", value: device.serial })}
                >
                  <span className="dc-device-symbol">
                    <Icon name={isEmulatorSerial(device.serial) ? "monitor" : "phone"} />
                    <i className={`dc-led${device.usable ? "" : " muted"}`} aria-hidden="true" />
                  </span>
                  <span className="dc-device-id">
                    <strong>{device.serial}</strong>
                    <small>
                      {device.state}
                      {isEmulatorSerial(device.serial)
                        ? " · 模拟器"
                        : ` · ${deviceTransport(device.serial)}`}
                      {!device.usable && repairHintForState(device.state)
                        ? ` · ${repairHintForState(device.state)}`
                        : ""}
                    </small>
                  </span>
                  <span className={`dc-device-version${device.usable ? "" : " muted"}`}>
                    {device.usable ? "可用" : "受限"}
                  </span>
                </button>
                {isEmulatorSerial(device.serial) ? (
                  <button
                    type="button"
                    className="dc-small-button danger"
                    disabled={avdBusy !== null}
                    title="关闭此模拟器（adb emu kill）"
                    onClick={() => void handleStopEmulator(device.serial)}
                  >
                    {avdBusy === device.serial ? "关闭中…" : "关闭"}
                  </button>
                ) : null}
              </div>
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
            avds.map(avd => {
              const runningOnline = avd.ownedByUs && devices.some(device => isEmulatorSerial(device.serial));
              return (
                <div
                  key={avd.name}
                  className="dc-device dc-device-avd"
                  role={avd.ownedByUs ? "button" : undefined}
                  tabIndex={avd.ownedByUs ? 0 : undefined}
                  onClick={() => avd.ownedByUs && handleSelectAvd(avd)}
                  onKeyDown={event => {
                    if (avd.ownedByUs && (event.key === "Enter" || event.key === " ")) {
                      event.preventDefault();
                      handleSelectAvd(avd);
                    }
                  }}
                >
                  <span className="dc-device-symbol">
                    <Icon name="monitor" />
                    <i className={`dc-led${runningOnline ? "" : " muted"}`} aria-hidden="true" />
                  </span>
                  <span className="dc-device-id">
                    <strong>{avd.name}</strong>
                    <small>
                      {avd.ownedByUs
                        ? runningOnline
                          ? "运行中 · 点击选中"
                          : "启动中 · 无窗口后台运行"
                        : "本机虚拟设备 · 未运行"}
                    </small>
                  </span>
                  {avd.ownedByUs ? (
                    <button
                      type="button"
                      className="dc-small-button danger"
                      disabled={avdBusy !== null}
                      onClick={event => {
                        event.stopPropagation();
                        void handleStopAvd(avd.name);
                      }}
                    >
                      停止
                    </button>
                  ) : (
                    <button
                      type="button"
                      className="dc-small-button"
                      disabled={avdBusy !== null}
                      onClick={() => void handleStartAvd(avd.name)}
                    >
                      {avdBusy === avd.name ? "启动中…" : "启动"}
                    </button>
                  )}
                </div>
              );
            })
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
