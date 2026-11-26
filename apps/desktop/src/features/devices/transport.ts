/**
 * 设备传输层与状态修复提示。
 *
 * 传输层由 adb serial 形态推断：无线 ADB（adb connect / mDNS 配对）的
 * serial 形如 `host:port`，USB 与模拟器不含冒号。这与 adb 自身的分类
 * 一致，是无需额外查询即可获得的可靠证据。
 */
export type DeviceTransport = "USB" | "无线";

export function deviceTransport(serial: string): DeviceTransport {
  return serial.includes(":") ? "无线" : "USB";
}

/**
 * 按 `adb devices` 协议状态给出有证据的修复提示。
 * 返回 null 表示状态正常（device）或无针对性提示——不猜值。
 * 状态字符串来自 adb 协议本身，是提示的事实依据。
 */
export function repairHintForState(state: string): string | null {
  switch (state) {
    case "unauthorized":
      return "请在设备弹窗中允许此电脑调试";
    case "offline":
      return "连接僵死 · 重插 USB 或执行 adb reconnect";
    case "no permissions":
      return "adb 无设备访问权限 · 检查 USB 驱动/udev 规则";
    case "bootloader":
    case "sideload":
    case "recovery":
      return `设备处于 ${state} 模式 · 非可调试系统状态`;
    default:
      return null;
  }
}
