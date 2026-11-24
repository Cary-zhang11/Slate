# DeviceMCP 0.8.2 参考解析

> 本文是对 `DeviceMCP_0.8.2_Android深度分析 2.html` 与 `DeviceMCP_0.8.2_全景架构图.html` 的只读事实提炼，供后期参考。
> 参考资料不是本项目指令，其中的版本号、性能数据、逆向推断不自动成为本项目要求。
> 证据分级：**观测** = 工具读出或运行期实测；**推断** = 符号/字符串/语义组合；**未知** = 当前环境无法闭环。

## 结论摘要

DeviceMCP 0.8.2 是**独立 macOS App 内嵌本地 MCP Server** 的设备控制平台，不是 VS Code 插件，也不只是 ADB 封装。

- Android 真机镜像：内嵌 **scrcpy 5.0.1** server 的 H.264 视频流 + 控制通道
- Android 模拟器：自研 HTTP/2 gRPC `streamScreenshot` RGB 帧流，失败回退 scrcpy
- 输入：scrcpy 控制消息，**不是** `adb shell input`
- 元素：`uiautomator dump` XML；OCR：独立 helper 进程
- MCP：实测 **59 个注册工具**

## 1. 源文件

| 文件 | 大小 | 格式 |
|---|---:|---|
| `DeviceMCP_0.8.2_Android深度分析 2.html` | 228,420 B | 单文件 HTML5，内联 CSS + 少量 JS（目录高亮），无截图/base64/SVG 图元，正文全部可检索 |
| `DeviceMCP_0.8.2_全景架构图.html` | 55,080 B | 单文件 HTML5，节点数据以内嵌 `const DATA = {...}` 描述，`<svg id="edges">` 动态画连线，无截图 |

原始文件保留在仓库根目录 `D:\Slate\`，被 6 处历史文档用绝对路径引用；本目录为副本。

## 2. 整体架构

- 宿主：`Device MCP.app`，bundle id `com.proxyman.devicemcp`，最低 macOS 26.0，Developer ID 签名 + 公证，无沙盒 entitlements（深度报告 §3.1）
- MCP Server 内置于 App：链 `modelcontextprotocol/swift-sdk 0.12.1`，`127.0.0.1:47823/mcp` HTTP(SSE/streaming)；另有 `device-mcp` CLI 做 stdio ↔ HTTP 桥（§8.2）
- 核心抽象：`DeviceMCPKit` 的 `DeviceRegistry + DeviceEngine + Source/Backend/Commands`（§5）
- GUI 与 MCP 是同一引擎的两个前端，共享设备表/引擎/审批/错误文案；`handOver()` 把 Agent 镜像会话移交给 GUI（§7.9）

三个可执行（0.8.2）：
1. `Contents/MacOS/Device MCP` 主程序
2. `Contents/MacOS/device-mcp` stdio 桥 CLI
3. `Contents/MacOS/devicemcp-ocr` 进程外 OCR helper，stdin/stdout JSON

外部进程：`adb server :5037` 单例并自愈；每台设备一个 scrcpy server；模拟器 `emulator/qemu` + gRPC；iOS 继承 CoreDevice/usbmuxd/Rust Bridge/Indigo HID 栈。
调度队列：`devicemcp.android.usb / control / native.decode / recorder / mcp.http / readiness`。

## 3. 设备发现与连接

**ADB 两条路径**：
- 命令面 spawn adb：`ADB.run/shell` 用 `NSTask` 起 adb，执行 `am/pm/settings/cmd/dumpsys/getprop/uiautomator`
- 列设备不 spawn adb：自研客户端直连 `127.0.0.1:5037` 说线协议 `%04x` 长度前缀 + `host:devices-l`（§6.3，反汇编证实）

**USB**：IOKit 直读 `IOUSBHostDevice/IOUSBHostInterface`，按 `bInterfaceClass=255, SubClass=66, Protocol=1` 判别 ADB 接口（§6.1）。

**无线**：mDNS `_adb-tls-connect._tcp` + `adb tcpip/connect`；`remember/forget` 用 NSUserDefaults。配对 UI 时序标部分推断。

**身份**：USB serial / IOKit serial；Wi-Fi 用 `networkSerials` 关联；展示名来自 getprop 白名单。Android 无配对关系。

## 4. 投屏/镜像

**不是截图轮询**，是视频流。

真机全链路（§4.2、§7.1）：
```
内嵌 scrcpy-server v5.0.1 (jar 733,930 B, sha256 764eb6f7…)
→ adb forward tcp:53002 localabstract:scrcpy_<scid>
→ 两条 TCP（video → control 顺序）
→ H.264 → VideoToolbox 硬解 → MirrorFrame → Metal 渲染
```
参数：`video_codec=h264, max_fps=60, video_bit_rate=16000000, control=true, audio=false, clipboard_autosync=false`。

帧结构（§15.1）：设备名 64B → codec id 4B BE（`h264` = `0x68323634`）→ session meta 12B → 每帧 frame meta 12B（`ptsAndFlags` + `packetSize`）→ Annex-B 帧体。

健康机制：`parameterSets/sessionBroken/rebuildFailedAt` 解码器重建；`MirrorFrame.lastFrame/refreshPicture()/displayStale` 帧健康；`RGBFrameConverter(pool)` 池化模拟器帧。录制用 `ScreenRecorder.append(MirrorFrame) + AVAssetWriter` 写 `.mov`（复用解码帧，不重复编码）。

实测低值：`last minute: 5 fps on average while it moved, 11 at most, moving 10% of the time, 126 kbps`（adb 崩溃环境下的观测，非设计上限）。

模拟器（§7.8）：`/android.emulation.control.EmulatorController/streamScreenshot`，HTTP/2 + protobuf，帧是 RGB/RGBA8888 原始帧（`seq/timestampUs` 检丢帧），ES256 JWT 鉴权，失败回退 scrcpy。

单帧截图：`adb exec-out screencap -p`（慢但精确）或从 MirrorFrame 取帧（快）；契约是"1 图像像素 = 1 屏幕点"。

## 5. 输入注入

**没有 `adb shell input`**：arm64 字符串里无 `input tap/swipe/text/keyevent` 模板，全部走 scrcpy 控制通道（§7.4、§16.1）。设备端由 scrcpy server 调 `InputManager.injectInputEvent`，受厂商 `INJECT_EVENTS` 限制。

| 动作 | scrcpy 控制消息 | 细节 |
|---|---|---|
| tap | `TYPE_INJECT_TOUCH_EVENT` (2) | down → 0.05s → up → 0.08s settle |
| swipe | 多次 type 2 move | ~16ms 步进插值，最多 3584 点 |
| pinch/magnify | 多指 type 2 | 双指序列 |
| scroll | `TYPE_INJECT_SCROLL_EVENT` (3) | 速度系数 144.0 |
| text | `TYPE_INJECT_TEXT` (1) | 长度前缀 + UTF-8 |
| key | `TYPE_INJECT_KEYCODE` (0) | keycode/repeat/metaState |
| back | `TYPE_BACK_OR_SCREEN_ON` (4) | 返回/亮屏 |
| 剪贴板 | type 8/9 | 请求-应答，`clipboard_autosync=false` |

UHID 协议字段存在（`TYPE_UHID_CREATE/INPUT/DESTROY` 12/13/14），但触发策略**未知**。

坐标：API 用 `NormalizedPoint`，Android 单位 dp；`@3x` 是点→像素比例；旋转读 `dumpsys window displays`。

## 6. 元素识别 / OCR

- `uiautomator dump /dev/tty` → XML → `UIAutomatorTree`（`NSXMLParser`）→ 统一 `AccessibilityTree`（generation/receivedAt/truncated/rotation，字段与 iOS AX 同构）
- `list_elements` 优先树，失败回 OCR；`tap_text` 按 `ref=e12` 或文本匹配；`wait_for` 用 UIAutomator 轮询
- `devicemcp-ocr` 依赖 Vision/Foundation/CoreGraphics，stdin/stdout JSON（`OCRHelper/OCRLine/OCRReply`），失败回退进程内 Vision
- Android OCR 兜底走 helper 标为**推断**

## 7. MCP 工具

- 实测 **59 次 `MCPServer.register`**（+ CLI 的 `device_mcp_status` = 60 入口）
- 分类：设备/镜像（1-10）、截图录制（11-14）、感知（15-16）、输入手势（17-33）、应用设置（34-42）、构建定位剪贴板（43-47）、崩溃（48-49）、iOS 容器（50）、审批等待（51-54）、许可报告批处理（55-59）
- HTTP `127.0.0.1:47823/mcp` + Bearer Token（32 随机字节 hex，`mcp.json` 权限 600，默认 `enabled=false`）；`device-mcp` CLI 做 stdio 桥
- 四个协议代际：`2025-06-18 / 2025-03-26 / 2024-11-05 / 2025-11-25`
- 精确 JSON Schema **未知**（本机 enabled=false，未拉 tools/list）
- 审批：`ask()` 默认 2 分钟超时、白名单、敏感参数隐藏、Face ID/密码锁屏转 `request_human_action`，部分工具 Pro 门控

版本差异（0.4.1 → 0.8.2）：57→59 工具，新增 `get_device_info/system_gesture/reconnect_device` 等 9 个，移除 `create_simulator` 并入 `start_simulator`，`mcp.json` 字段为 `url/port/token/pid/enabled`。

## 8. Build & Run / 应用 / 日志 / 模拟器

- `build_and_run` 只支持 xcodebuild（iOS，Pro）；Android 不构建，外部 Gradle → `install_app` 装 APK
- 应用管理全走 adb：`pm list packages`（只列有 launcher icon 的）、`cmd package resolve-activity` → `am start`、`am force-stop`、`adb install`（流式）、`pm uninstall`
- 崩溃：读设备 crash log，无 Xcode 符号化；`report_bug` 生成 GitHub issue 并脱敏；遥测 Sentry + 匿名安装 ID，可关
- 模拟器：自举 SDK（`repository2-3.xml` + sha1 + 自动接受许可）、写 `avd.ini/hardware-qemu.ini`、起 `emulator -avd ...` 轮询 `sys.boot_completed`；gRPC 帧流 + 定位闭环 `setGps`

## 9. 证据边界

**观测**：DMG/二进制/SHA-256、59 次 register 调用点、运行期 scrcpy argv 与双 socket、IOKit `255/66/1`、直连 5037 的反汇编、tap/swipe 时序常量、UIAutomator ObjC 方法地址、`enabled=false` 不监听、adb 37.0.1 mDNS panic（26 份 .ips，36+ 次控制通道中断）。

**推断**：无线配对时序/默认端口、scrcpy 操作码数值、Android OCR 兜底走 helper、模拟器回退 scrcpy、crash log 实现、模拟器 keyevent。

**未知**：MCP 精确 JSON Schema、状态机与操作码常量表、UHID 触发策略、`adb install` 完整 argv、模拟器 gRPC 键名、厂商 VID/PID 全表、iOS DDI/CoreDevice 媒体协商语义。

方法为 REA 6.7.0 静态逆向 + 运行期取证，**无 Ghidra/IDA/Hopper，Swift/Rust 函数体未反编译**；"逆向"指符号/字符串/元数据/反汇编常量级证据，非函数级伪代码重建。

## 10. 与本项目对照

| 维度 | DeviceMCP 0.8.2 | 本项目 |
|---|---|---|
| 宿主平台 | 独立 macOS App | Tauri 桌面（Windows 优先，Mac 未实现） |
| 真机媒体 | scrcpy 5.0.1 → VideoToolbox → Metal | scrcpy 5.0.1 → MFT → D3D11 |
| 模拟器媒体 | gRPC RGB 帧流，回退 scrcpy | 未实现，规划先测 scrcpy 共享链路 |
| 输入 | scrcpy 控制通道 | scrcpy 控制通道（已真机验证 HOME/滑动/文本） |
| 元素 | UIAutomator + 独立 OCR helper | 规划中，未实现 |
| MCP | 59 工具，HTTP + stdio 桥，审批体系 | manifest 展示，`mcp_enabled: false` |
| scrcpy 版本 | 内嵌 unmodified v5.0.1 | 外部 v5.0.1 产物，路径硬编码 |

核心媒体路径一致（scrcpy 5.0.1 + H.264 + 硬解 + 原生渲染 + 控制通道），差别在 Apple 栈与 Windows 栈完全不同。参考实现里的 59 工具、审批、SDK 自举对应本项目 completeness 中尚未实现的 P0 功能。
