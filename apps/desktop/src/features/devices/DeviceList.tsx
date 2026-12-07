import { useCallback, useEffect, useRef, useState, type Dispatch, type MouseEvent } from "react";
import type { ConsoleAction, ConsoleState } from "../../consoleState";
import { listDevices, type DiscoveredDeviceView } from "../../hooks/useDevices";
import {
  avdDeviceSerial, defaultDeviceSerial, isEmulatorSerial, listAvds, observeAvdLaunch,
  startAvd, stopAvd, stopEmulator, type AvdInfo, type AvdLaunchWatch
} from "../../hooks/useAvd";
import { Icon } from "../../components/Icon";
import { deviceTransport, repairHintForState } from "./transport";

interface Props {
  state: ConsoleState;
  dispatch: Dispatch<ConsoleAction>;
  onResizeStart: (event: MouseEvent<HTMLDivElement>) => void;
  onDevicesChange: (devices: DiscoveredDeviceView[]) => void;
}

interface Discovery {
  scan: number;
  avdScan: number;
  devices: DiscoveredDeviceView[];
  avds: AvdInfo[];
  deviceError: string;
  avdError: string;
}

interface BootWatch extends AvdLaunchWatch {
  firstScan: number;
  selectionRevision: number;
}

const avdAuthHint = "请停止后重试；若仍未授权，可在 Android Studio 的模拟器窗口内确认调试。";

function sameDevices(previous: DiscoveredDeviceView[], next: DiscoveredDeviceView[]): boolean {
  return previous.length === next.length && previous.every((device, index) => {
    const candidate = next[index];
    return device.serial === candidate.serial && device.state === candidate.state && device.usable === candidate.usable;
  });
}

export function DeviceList({ state, dispatch, onResizeStart, onDevicesChange }: Props) {
  const [discovery, setDiscovery] = useState<Discovery>({
    scan: 0, avdScan: 0, devices: [], avds: [], deviceError: "", avdError: ""
  });
  const { devices, avds, deviceError, avdError } = discovery;
  const [refreshing, setRefreshing] = useState(false);
  const [avdBusy, setAvdBusy] = useState<string | null>(null);
  const [bootWatch, setBootWatch] = useState<BootWatch | null>(null);
  const scanRef = useRef(0);
  const deviceProbe = useRef<Promise<void> | null>(null);
  const avdProbe = useRef<Promise<void> | null>(null);
  const lastSelectionScan = useRef(0);
  const selectionRevision = useRef(0);
  const reportedUnauthorizedLaunch = useRef<number | null>(null);
  const scanAvds = (state.viewMode === "full" && !state.sideHidden) || bootWatch !== null || avdBusy !== null;
  const scanAvdsRef = useRef(scanAvds);
  scanAvdsRef.current = scanAvds;

  useEffect(() => onDevicesChange(devices), [devices, onDevicesChange]);

  const refresh = useCallback(async (silent = true) => {
    if (!silent) setRefreshing(true);
    // A slow AVD console probe must never block the ADB picker.
    if (!deviceProbe.current) {
      const scan = ++scanRef.current;
      deviceProbe.current = listDevices().then(
        found => setDiscovery(previous => ({
          ...previous, scan, deviceError: "",
          devices: sameDevices(previous.devices, found) ? previous.devices : found
        })),
        error => setDiscovery(previous => ({ ...previous, scan, deviceError: String(error) }))
      ).finally(() => { deviceProbe.current = null; });
    }
    if (scanAvdsRef.current && !avdProbe.current) {
      const avdScan = ++scanRef.current;
      avdProbe.current = listAvds().then(
        avds => setDiscovery(previous => ({ ...previous, avdScan, avds, avdError: "" })),
        error => setDiscovery(previous => ({ ...previous, avdScan, avdError: String(error) }))
      ).finally(() => { avdProbe.current = null; });
    }
    if (silent) return;
    try {
      await Promise.all([deviceProbe.current, avdProbe.current]);
    } finally {
      setRefreshing(false);
    }
  }, []);

  useEffect(() => {
    void refresh(false);
    const timer = window.setInterval(() => void refresh(true), 3000);
    return () => window.clearInterval(timer);
  }, [refresh]);

  useEffect(() => {
    if (scanAvds) void refresh(true);
  }, [refresh, scanAvds]);

  // Detect a selection change from the compact picker too, and never steal it back.
  useEffect(() => {
    selectionRevision.current += 1;
  }, [state.selectedSerial]);

  // A deadline still fires if discovery errors or never resolves.
  useEffect(() => {
    if (!bootWatch) return;
    const timeout = window.setTimeout(() => {
      setBootWatch(null);
      dispatch({
        type: "feedback",
        value: reportedUnauthorizedLaunch.current === bootWatch.launchId
          ? `模拟器 ${bootWatch.name} 等待 ADB 授权超时 · ${avdAuthHint}`
          : `模拟器 ${bootWatch.name} 尚未就绪 · 冷启动可能较慢，可稍后从设备列表选中`
      });
    }, Math.max(0, bootWatch.deadline - Date.now()));
    return () => window.clearTimeout(timeout);
  }, [bootWatch, dispatch]);

  useEffect(() => {
    if (avdBusy) return;
    if (bootWatch) {
      if (Math.min(discovery.scan, discovery.avdScan) < bootWatch.firstScan) return;
      const status = observeAvdLaunch(bootWatch, avdError ? null : avds, deviceError ? null : devices, Date.now());
      if (status === "ready") {
        setBootWatch(null);
        const autoSelect = selectionRevision.current === bootWatch.selectionRevision;
        if (autoSelect) dispatch({ type: "select-device", value: bootWatch.serial });
        dispatch({
          type: "feedback",
          value: `模拟器 ${bootWatch.name} 已就绪 · ${bootWatch.serial}${autoSelect ? " · 已选中" : " · 保留当前设备选择"}`
        });
      } else if (status === "exited") {
        setBootWatch(null);
        dispatch({ type: "feedback", value: `模拟器 ${bootWatch.name} 在就绪前退出 · 未切换设备` });
      } else if (status === "unauthorized" && reportedUnauthorizedLaunch.current !== bootWatch.launchId) {
        reportedUnauthorizedLaunch.current = bootWatch.launchId;
        dispatch({ type: "feedback", value: `模拟器 ${bootWatch.name} · ADB 未授权 · ${avdAuthHint}` });
      } else if (status === "waiting" && !deviceError
        && reportedUnauthorizedLaunch.current === bootWatch.launchId
        && devices.some(device => device.serial === bootWatch.serial && device.usable)) {
        reportedUnauthorizedLaunch.current = null;
        dispatch({ type: "feedback", value: `模拟器 ${bootWatch.name} · ADB 已连接，等待 Android 启动完成…` });
      }
      return;
    }
    if (deviceError || discovery.scan === lastSelectionScan.current) return;
    lastSelectionScan.current = discovery.scan;
    const next = defaultDeviceSerial(state.selectedSerial, devices);
    if (next !== state.selectedSerial) dispatch({ type: "select-device", value: next });
  }, [avdBusy, bootWatch, discovery, avds, avdError, devices, deviceError, state.selectedSerial, dispatch]);

  const selectDevice = (serial: string) => {
    selectionRevision.current += 1;
    dispatch({ type: "select-device", value: serial });
  };

  const handleStartAvd = async (name: string) => {
    if (avdBusy || bootWatch) return;
    const revision = selectionRevision.current;
    setAvdBusy(name);
    try {
      const result = await startAvd(name);
      if (!result.started) {
        dispatch({ type: "feedback", value: result.reason ?? `未启动模拟器 ${name}` });
        return;
      }
      if (result.name !== name || !result.serial || !isEmulatorSerial(result.serial) || result.launchId == null) {
        throw new Error("启动命令未返回可验证的实例标识");
      }
      setBootWatch({
        name, serial: result.serial, launchId: result.launchId, deadline: Date.now() + 90_000,
        firstScan: scanRef.current + 1, selectionRevision: revision
      });
      dispatch({
        type: "feedback",
        value: `模拟器 ${name} · 无窗口后台运行 · 等待 Android 启动完成…`
      });
    } catch (error) {
      dispatch({ type: "feedback", value: `启动模拟器失败 · ${String(error)}` });
    } finally {
      setAvdBusy(null);
      void refresh(true);
    }
  };

  const handleStopAvd = async (name: string) => {
    if (avdBusy) return;
    setAvdBusy(name);
    try {
      await stopAvd(name);
      setBootWatch(watch => watch?.name === name ? null : watch);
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
      setBootWatch(watch => watch?.serial === serial ? null : watch);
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
        </div>
      </div>

      <div className="dc-side-scroll">
        <div className="dc-device-group">
          <div className="dc-group-label">已连接设备</div>
          {devices.length === 0 ? (
            <div className="dc-empty-list">
              <span className="dc-empty-hint">
                {deviceError ? `发现失败 · ${deviceError}` : "未发现 ADB 设备"}
              </span>
              <small>请连接 USB 真机并授权调试，或在下方启动模拟器</small>
            </div>
          ) : (
            devices.map(device => {
              const emulator = isEmulatorSerial(device.serial);
              const knownAvd = avds.find(avd => avd.serial === device.serial);
              const unauthorized = emulator && !deviceError && device.state === "unauthorized";
              const booting = bootWatch?.serial === device.serial
                || (!!knownAvd?.ownedByUs && (!!avdError || !knownAvd.ready));
              const ready = device.usable && !booting;
              return (
                <div key={device.serial} className="dc-device-row">
                  <button
                    type="button"
                    className="dc-device"
                    aria-pressed={state.selectedSerial === device.serial}
                    disabled={booting || !!deviceError}
                    title={unauthorized ? `ADB 未授权 · ${avdAuthHint}` : undefined}
                    onClick={() => selectDevice(device.serial)}
                  >
                    <span className="dc-device-symbol">
                      <Icon name={emulator ? "monitor" : "phone"} />
                      <i className={`dc-led${ready ? "" : " muted"}`} aria-hidden="true" />
                    </span>
                    <span className="dc-device-id">
                      <strong>{device.serial}</strong>
                      <small>
                        {unauthorized ? "ADB 未授权" : device.state}
                        {emulator
                          ? ` · ${knownAvd && !avdError ? knownAvd.name : "模拟器"}`
                          : ` · ${deviceTransport(device.serial)}`}
                        {!unauthorized && !device.usable && repairHintForState(device.state)
                          ? ` · ${repairHintForState(device.state)}`
                          : ""}
                      </small>
                    </span>
                    <span className={`dc-device-version${ready ? "" : " muted"}`}>
                      {unauthorized ? "待授权" : ready ? "可用" : booting ? "等待启动" : "受限"}
                    </span>
                  </button>
                  {emulator && (
                    <button
                      type="button"
                      className="dc-small-button danger"
                      disabled={avdBusy !== null || !!deviceError}
                      title="关闭此模拟器（adb emu kill）"
                      onClick={() => void handleStopEmulator(device.serial)}
                    >
                      {avdBusy === device.serial ? "关闭中…" : "关闭"}
                    </button>
                  )}
                </div>
              );
            })
          )}
        </div>

        <div className="dc-device-group">
          <div className="dc-group-label">模拟器（AVD）</div>
          {avdError && <div className="dc-empty-list" role="status">读取 AVD 失败 · {avdError}</div>}
          {!avdError && avds.length === 0 ? (
            <div className="dc-empty-list">
              <span className="dc-empty-hint">未发现已安装的 AVD</span>
              <small>用 Android SDK 创建虚拟设备后出现在这里</small>
            </div>
          ) : (
            avds.map(avd => {
              const target = avdError || deviceError ? null : avdDeviceSerial(avd, devices);
              const unauthorized = !deviceError && devices.some(device =>
                device.serial === avd.serial && device.state === "unauthorized");
              const description = avd.ownedByUs
                ? unauthorized ? "ADB 未授权 · 无法投屏"
                  : target ? `${target} · 无窗口 · 已就绪` : "无窗口 · 等待 Android 就绪"
                : avd.externalCount > 1
                  ? `外部实例 ${avd.externalCount} 个 · 请按序列号选择`
                  : avd.externalCount === 1
                    ? `${avd.serial} · 外部实例${target ? "" : " · 未就绪"}`
                    : "未检测到运行实例 · 无窗口启动";
              return (
                <div key={avd.name} className="dc-device-row">
                  <button
                    type="button"
                    className={target ? "dc-device" : "dc-device dc-device-avd"}
                    disabled={!target}
                    aria-pressed={!!target && state.selectedSerial === target}
                    title={unauthorized ? `${description} · ${avdAuthHint}` : description}
                    onClick={() => { if (target) selectDevice(target); }}
                  >
                    <span className="dc-device-symbol">
                      <Icon name="monitor" />
                      <i className={`dc-led${target ? "" : " muted"}`} aria-hidden="true" />
                    </span>
                    <span className="dc-device-id">
                      <strong>{avd.name}</strong>
                      <small>{description}</small>
                    </span>
                  </button>
                  {avd.ownedByUs ? (
                    <button
                      type="button"
                      className="dc-small-button danger"
                      disabled={avdBusy !== null || !!avdError}
                      onClick={() => void handleStopAvd(avd.name)}
                    >
                      {avdBusy === avd.name ? "停止中…" : "停止"}
                    </button>
                  ) : avd.externalCount === 0 ? (
                    <button
                      type="button"
                      className="dc-small-button"
                      disabled={avdBusy !== null || !!bootWatch || !!avdError}
                      onClick={() => void handleStartAvd(avd.name)}
                    >
                      {avdBusy === avd.name || bootWatch?.name === avd.name ? "启动中…" : "启动"}
                    </button>
                  ) : null}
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
