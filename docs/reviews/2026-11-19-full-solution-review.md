# Device Console 全方案复核

日期：2026-11-19  
状态：方案复核，不是已批准的产品规格、实现计划或兼容性认证。

## 1. 结论摘要

总体方向成立：构建一款以 Windows 为主要使用平台的本地桌面设备控制台，向用户提供人工操作和外部 AI Agent 使用的 MCP 服务；macOS 版本必须覆盖 Android 与 iOS 真机和模拟器。

方案尚未达到可直接开工的规格完整度。主要缺口不是“再添几个工具”，而是：

1. **iOS 私有协议是产品成立风险，不是普通平台适配。**CoreDevice、DDI/RSD、Indigo HID、媒体协商和远程 AX 不能因为参考文档给出拆解就视为可维护的产品接口。必须先做 Mac/iOS 原型验证，并评估分发路径、系统升级兼容和许可风险。
2. **Windows 是主要用户平台，工程顺序必须优先，但不能把它定义成整个产品。**先验证 Windows 原生视频嵌入、中文输入、ADB 共存和实际安装包；同时早期验证 iOS 最难链路，避免投入后才发现必需平台无法交付。
3. **跨平台 API 不应假装能力完全一致。**共享数据模型和动作语义可以复用；平台差异、可选能力、权限状态、版本限制与失败类型必须显式表达。
4. **范围必须分层。**首发闭环是设备接入、实时镜像与输入、应用/截图、元素感知、MCP 与项目 Build & Run。定位、设备设置、完整崩溃符号化、第三方模拟器生命周期等应是分级能力，不要与核心闭环承诺同等完成度。
5. **尚有产品决策没有确认。**最低 OS、音频录制、第三方模拟器支持、MCP 客户端清单、发行渠道及 Android/iOS 版本矩阵会影响实现和分发，不能由参考文件或技术偏好代替用户决策。

建议暂时保留 Tauri + React + Rust 为候选方案，但**不是无条件定案**：原生媒体表面嵌入和 Windows/macOS 安装包必须先通过技术 Spike。没有 Spike 结果，不应开始大规模 GUI 和设备协议实现。

## 2. 证据和要求的分界

### 已确认的产品方向

- Windows：Android 真机、Android 模拟器；明确不做 Windows iOS 调试或跨机器 Mac 桥接。
- macOS：Android 真机、Android 模拟器、iPhone/iPad、iOS 模拟器。
- Windows 预计后期使用最多，应作为主要体验与验收投入平台。
- 产品同时提供 GUI 人工操作和本地 MCP，让外部 Agent 操作同一设备能力。
- 项目页和 Build & Run 是必需能力；首批构建适配原生 Android Gradle 和原生 iOS Xcode 项目。Flutter / React Native 构建适配可以后续开发；这不影响控制已安装的 Flutter/RN 应用。
- 用户提供的七张 DeviceMCP 截图是 UI 参考。不得复制实际品牌、设备标识、版本付费标识或水印。
- 当前方向不包含内置 AI 对话/模型账户、云设备农场、跨机器服务或商业计费系统。

### 参考资料的角色

本地材料：

- `D:\Slate\DeviceMCP_0.8.2_Android深度分析 2.html`
- `D:\Slate\DeviceMCP_0.8.2_全景架构图.html`
- `D:\Temp\codex-clipboard-abb967bf-5b65-41ad-b9fe-cd984eaf8243.png`
- `D:\Temp\codex-clipboard-eb585f1c-0121-46d2-a7a1-457a8367ff6e.png`
- `D:\Temp\codex-clipboard-74d3d1ae-98cf-4412-955e-fb0f245ccbc3.png`
- `D:\Temp\codex-clipboard-b8e5070b-b85f-4fd7-a29a-e45bcb5905f0.png`
- `D:\Temp\codex-clipboard-64354e23-598b-40ed-8d5c-69d69e2af893.png`
- `D:\Temp\codex-clipboard-f629a756-09d2-4456-b8d7-b1ef778c86d2.png`
- `D:\Temp\codex-clipboard-3dda47f4-9b90-469c-844f-ecb855a35bee.png`

报告第 18 章的 AndroMeld 结构、Windows 结论和工作量，以及架构图 B2/B3/B4/B6 等内容，是**参考材料中的分析结论**，不是本项目已经测试或授权采用的实现。

特别注意：

- 报告明确指出它的静态逆向、运行期观察和推断有不同证据强度；部分方法体未反编译，部分 iOS 证据依赖当前工作区不存在的旧报告/原始抓包。
- 报告对具体 DeviceMCP 版本、测试机、macOS 版本与性能参数的观察不能泛化为我们的产品指标。
- 报告中 iOS CoreDevice 方案的字段、帧率、触摸报文和 `idevice` 版本都不等于公开、稳定、可保证兼容的 API。
- 文件中的“Windows iOS 不可行”是该参考产品实现路线的判断；本产品的 Windows 不做 iOS 是用户需求，不需要从该判断推出。
- 截图中的 macOS 窗口细节、付费 UI 和示例设备/Agent 配置不是产品需求。

## 3. 完整用户工作流与闭环

定义产品成功标准为以下闭环在真实发行版上成立，而不是工具数量达到参考产品数量：

1. 安装应用，在不破坏现有 Android Studio/Xcode 和 ADB 环境的前提下检测可用工具。
2. 连接 Android 真机或官方 AVD；Mac 另可连接 iOS 真机或 iOS Simulator。
3. 对每台设备展示“已发现、已授权、画面就绪、输入就绪、感知就绪”等独立状态和可执行修复建议。
4. 在主窗口镜像真实设备；鼠标、键盘、文本、剪贴板及手势按平台能力工作；旋转、缩放和 DPI 变化时点击坐标仍正确。
5. 查看/启动应用、截图、录屏、读取元素树/OCR 和日志。
6. 直接打开项目，正确选目标模块/方案、构建变体和目标设备；构建后安装并启动准确产物，失败日志可定位。
7. MCP 客户端连接同一应用；审批、接管、断线与取消任务不产生幽灵动作。
8. 应用退出、升级、设备拔出或进程崩溃时，仅清理本产品拥有的资源，不破坏共享 ADB、用户模拟器或未结束构建。

任何一个必需平台都必须走完此闭环。macOS 能连接设备不等于已交付 iOS；Windows 能显示 ADB 列表不等于可以可靠投屏和操作。

## 4. 范围与优先级建议

### P0：首发闭环

- Android 真机：USB 和 Android 无线调试配对/连接。
- Android 官方 AVD：发现、创建、启动、停止；连接后走 ADB + scrcpy 的同一媒体/输入主路径。
- macOS 上对应 Android 能力。
- macOS iOS 真机与 Simulator：用户要求的完整调试能力，作为不可删除的发布门槛；先做高风险原型。
- 实时镜像、触控/手势、基本按键和明确报告策略的文本输入。
- 设备/会话状态、截图、基础录屏、应用列表/启动/安装。
- UIAutomator / iOS AX 能力及 OCR 降级，输出清楚标记数据来源、快照时间和限制。
- 本地 MCP、基础审批、取消、手工接管和动作审计。
- Android Gradle、iOS Xcode 原生项目 Build & Run。
- 七张截图确定的主窗口信息架构，使用各系统窗口框架适配 Windows/macOS。

### P1：首发后或经原型验证再纳入

- Android 和 iOS 设备设置的广泛控制矩阵。
- 位置、传感器、系统日志和崩溃报告深度分析/符号化。
- 高级多设备并发、批量动作、多窗口会话。
- 局域网服务或 HTTP MCP；默认不对局域网开放。
- 第三方 Android 模拟器的兼容与生命周期管理。
- Android 音频/麦克风录制，以及媒体转码或分段策略。
- 私有 iOS 能力的跨多个 OS 版本维护和高级管理功能。

这不是把用户要求降级：P0 中的 Windows/macOS 设备范围及 Mac iOS 真机/模拟器仍为正式产品门槛。P1 只是避免把参考产品每一个工具都误读成首发必须项。

### 不应进入当前版本

- 内置 AI Chat 和模型账户/密钥管理。
- 云端设备池、远程中继或跨机器执行。
- 私有权限绕过、越狱/root 能力或暗中安装设备 Agent。
- 未明确商业需求前的 Free/Pro 许可/付费墙。
- 自研 Android 虚拟机/替代官方 Android Emulator。

## 5. 产品架构复核

### 建议的层次

1. **桌面体验层**：React 的设备列表、主镜像区、右侧 Inspector、项目和 MCP 页面；Windows/macOS 使用平台原生标题栏和文件/菜单行为。
2. **应用服务层**：设备注册、能力和权限状态、任务/会话、工具调用、审批接管、活动/审计、项目构建协调。
3. **平台共享核心**：设备/会话标识、坐标变换、动作/观察语义、超时/取消、错误类型、MCP 工具 schema、项目任务生命周期。
4. **平台设备适配**：Android ADB/scrcpy/UIAutomator；macOS iOS CoreDevice/公开可用 Apple 工具/CoreSimulator 路线。
5. **媒体与后台任务**：原生视频解码/呈现、录制封装、OCR、日志流、构建子进程。
6. **MCP host adapter**：stdio 进程入口与本地 IPC；可选 HTTP 传输适配，与设备引擎分离。

### 栈建议与边界

- **Tauri + React**：UI 与本机能力分层清楚，包体与资源占用倾向较低；必须验证 WebView2/WKWebView 内嵌原生画面、覆盖层、DPI、打包和辅助进程生命周期。
- **Rust shared core**：适合设备状态机、任务取消、协议解析与跨进程服务；iOS 设备链依赖应单独封装并采用经过审查的依赖，不因统一语言而重复实现 Xcode。
- **原生媒体表面**：高帧率编码流不应逐帧通过 JSON/React IPC。Windows、macOS 分别使用原生解码/渲染 adapter；截图/OCR 用有限、背压的帧请求通路。
- **macOS 原生构建**：调用 Xcode 提供的 `xcodebuild`、`devicectl`、`simctl` 等，并解析 scheme、destination 和产物；这些 CLI 需要已安装并正确选中的 Xcode。[S1]
- **非对称能力**：iOS 工具不在 Windows 显示为“伪实现”；统一 API 返回 capability、unsupported、permission-required、version-limited 等结构化结果。

不建议让“跨平台共享”变成一个巨大 DeviceEngine 接口，强制 iOS 和 Android 实现所有相同方法。采用稳定公共原语 + 有版本/权限条件的能力声明 + 平台扩展工具更可靠。

### 设备与任务数据流

- GUI 与 MCP 调用统一进入任务服务，之后进入设备会话，不各自实现一套命令。
- 一个物理设备建立规范身份记录，并将 USB、无线 serial、模拟器 ID 作为连接端点；端点变化不重复展示设备或错误地合并不同设备。
- 同设备的输入顺序化；不同设备可并行；构建、日志、OCR、媒体互不阻塞。
- `videoReady`、`inputReady`、`perceptionReady`、`installReady` 分开报告。
- 每次观察提供 device/session ID、display ID、snapshot generation、尺寸/旋转、来源、时间和截断状态。
- 非幂等动作以唯一 task ID 执行；结果不确定时报告 unknown，不盲重试。
- 重连/设备旋转/显示变化使旧坐标和元素引用失效。

## 6. Windows 专项结论

Windows 是主要平台，按交付质量分配更多验收资源。上一份 [Windows 专项复核](D:/Slate/docs/reviews/2026-11-18-windows-first-review.md) 的详细逐项分析仍适用，本节列出必须纳入全局方案的结论。

### Android 真机与 ADB

- ADB 是 Android 控制面主入口；设备驱动、USB 调试授权、离线/拒绝、厂商输入限制必须分别识别。
- `adb devices` 为空不能仅靠猜测说明是充电线、驱动、USB debug 或设备锁定。
- 不无条件启动第二个 ADB server，不重连时执行全局 `adb kill-server`；与 Android Studio、其他调试器的 server 版本/转发/连接行为做共存测试。
- 物理 USB 插拔通知仅触发刷新；设备状态以协议查询为准。
- Android 无线调试中的配对和连接是不同步骤；mDNS、VPN、防火墙或跨网段失败应允许诊断并支持人工地址连接。
- USB 与无线连接归并需凭设备信息验证，不能只按厂商/型号合并。
- 设备端 helper/残留只由任务拥有者清理；不动 ADB 密钥。
- Windows OEM 驱动可能需要单独安装，因此“内置 ADB”不能承诺“所有手机即插即用”。[S2]

### 媒体、输入和窗口

- 首选试验路线：scrcpy 编码流 → 原生解码/渲染 surface；用户 UI、Inspector、覆盖层与输入焦点共处产品主窗。
- 与开发模式分开验证签名/安装后的 Windows 包；测试跨屏、DPI 100–200%、旋转、最小化恢复、GPU reset 和拔线重连。
- scrcpy client-server 内部协议要求版本匹配，协议可能随版本变更；固定版本和校验值，升级时跑完整互操作测试。[S3]
- SDK 键盘、UHID、中文输入法、剪贴板文本和快捷键各自验收；不把“字符已发送”当成“目标应用收到且内容正确”。
- 密码字段默认拒绝 GUI/MCP 明文 fill；人工接管/敏感信息交由用户。
- Windows native video surface 在 Spike 通过前，Tauri 不能宣称已定案。

### 模拟器与 SDK

- Windows 初期以官方 Android AVD 为完整支持对象；对第三方模拟器只声明实际测试过的连接/控制级别。
- 官方 SDK Manager/AVD Manager 优先于自制仓库/XML下载器；尊重用户现有 SDK、许可和代理/离线环境。
- Android 官方 Windows 模拟器加速建议以 WHPX 为长期路线；官方说明 AEHD 退役日期为 2026-12-31，当前日期 2026-11-19，仍在未来，不能误写成已退役。[S4]
- AVD 的控制优先走标准 ADB/scrcpy；只有设备专有能力确有需要时才实现 gRPC，并正确认证、隔离端口和管理版本。
- 创建/停止操作以用户明确选择的 AVD 为对象；不启动/停止其他工具管理的设备。

### Windows Build & Run

- 复用 Gradle Wrapper，解析多模块、flavor/build type、APK split/AAB 产物，安装目标明确到单台设备；不能假定 `app-debug.apk` 或取最新文件即正确。
- 选择项目要求的 JDK/SDK，显示检查结果；不修改全局 `JAVA_HOME` 或覆写 Android Studio 设置。
- Windows `.bat` 入口有独特参数/编码行为，测试含空格、中文和多盘符路径。
- Gradle 插件和构建脚本可在主机执行代码；用户必须显式信任项目。构建不是安全沙箱。
- 取消本次构建只终止自有进程树，不全局杀 `java.exe` 或其他 Gradle daemon。
- AAB 仅作为构建产物时与可直接安装的 APK 分开呈现；如支持转换/部署需单独实现并测试。

## 7. macOS / iOS 专项结论

### macOS 上 Android

- 复用共享 Android 命令、模型和 MCP 语义，但单独实现 macOS 设备事件、进程、原生媒体、输入法和打包适配。
- 参考文件中 `adb 37.0.1` 在单台 macOS 27.0.1 分析机崩溃的证据，应作为该版本的回归用例线索，不能推广为所有 Mac/ADB 的普遍结论。
- macOS 设备 USB 访问、Apple Silicon/Intel、休眠唤醒与防火墙情形仍需真实测试。

### iOS 真机

实现分成发现/配对、Developer Mode 与信任、CoreDevice/RSD/RemoteXPC、DDI/runtime、媒体协商、触控/键盘 HID、AX/OCR、应用安装与管理、Xcode 构建部署等子路线。

核心风险：

- **参考逆向可作研究地图，不是兼容性承诺。**握手细节、私有服务名、硬编码报文和版本行为需逐一在本项目设备上证伪/证实。
- **把公开和私有接口标记清楚。**Xcode 的 `xcodebuild` / `devicectl` / `simctl` 是公开工具链入口；DeviceMCP 报告中的私有隧道、Indigo、远程 AX/媒体协商则是另一风险等级。[S1]
- **以设备/iOS 版本矩阵建立兼容能力。**未验证的 iOS 版本/功能应返回 unsupported 或 limited，不从参考报告单一版本推断全部支持。
- **DDI 获取、挂载、个性化、cryptex/runtime 选择和恢复，是独立能力/故障域**；不能视作“已安装 Xcode 就一定能用”。
- **AX/实时镜像/输入分别验收。**截图可用不等于 AX 可用；AX 不可用时 OCR 只能提供有限语义；镜像 live 不等于输入 ready。
- 新系统可能改变私有服务/握手；要估算持续逆向维护成本，不只一次性开发成本。

### iOS Simulator

- 优先使用随 Xcode 提供的 `simctl`、Simulator.app 和官方构建产物部署路径；私有 CoreSimulator framebuffer/HID 接口作为单独实验路径，不默认为稳定公共 API。[S1]
- 真机引擎与模拟器引擎分离：显示、坐标、触摸、设备状态与可访问性不能假设同一协议。
- Simulator 与真机性能/功能并不等价，应提供独立设备种类与状态。[S5]
- UI 必须能显示 Xcode/Simulator runtime 缺失、下载中、启动失败、锁定或 boot 未完成等具体阶段。

### iOS 发布/法务门槛

- 如依赖 Apple 私有 API，App Store 分发存在明确约束；Apple 的开发者条款对 App Store 应用要求 documented APIs，并禁止私有 API；App Store 还有沙盒、附加可执行文件/下载代码、后台进程等额外要求。[S6][S7]
- 因此必须在设计阶段决定：Mac 版采用 Developer ID + notarization 的站外分发，还是试图满足 Mac App Store 限制。不能把“可公证”误说成“Apple 审批了私有协议的合法性/兼容性”。Apple 明确说明 notarization 不等同 App Review。[S8]
- 若选择站外发行，仍需审阅开发者协议、Apple SDK/Xcode 使用条款、可下载运行时与依赖许可，并为签名、公证、更新、撤销与安全事件建立流程。
- 这是工程与产品分发风险判断，不是法律意见；正式发布前应由有权限的法律/合规人员审核。

## 8. 设备能力与平台矩阵

下表列的是产品目标，不代表已验证结果。能力公开前须有版本化测试记录。

| 能力 | Windows Android | macOS Android | macOS iOS 真机 | macOS iOS Simulator |
|---|---:|---:|---:|---:|
| USB/有线接入 | 必需 | 必需 | 必需 | 不适用 |
| Wi-Fi 接入 | Android Wireless Debugging | Android Wireless Debugging | 需验证受支持的配对/连接路线 | 主机本地 |
| 实时镜像 | 必需，Windows surface Spike gate | 必需 | 必需，私有媒体 Spike gate | 必需，Simulator adapter gate |
| 触摸/键盘 | 必需，含输入策略说明 | 必需 | 必需，HID 路线 gate | 必需，Simulator 输入路线 |
| 可访问性树 | UIAutomator | UIAutomator | AX 路线按系统版本 | Simulator AX 路线验证 |
| OCR | Windows adapter | macOS adapter | macOS adapter | macOS adapter |
| 安装/启动应用 | ADB | ADB | Xcode/公开工具/适配层 | `simctl`/Xcode |
| 新建/运行模拟器 | 官方 AVD | 官方 AVD | 不适用 | Xcode runtimes / Simulator |
| Build & Run | Gradle | Gradle | Xcode | Xcode |
| MCP | 本地服务 | 本地服务 | 与 GUI 共用会话服务 | 与 GUI 共用会话服务 |

“必须”是目标要求，不代表所有设备、所有 OEM、所有 OS 版本无条件支持。发布支持矩阵需明确最低测试版本、验证机型、限制和已知问题。

## 9. MCP、安全与操作语义

### MCP 范围

- 工具集围绕设备连接、observe、action、app lifecycle、screenshot/recording、project build/run、log 和 simulator；按 capability 动态呈现。
- 命令名与 schema 先定义稳定语义，不追求复制参考产品的 59 个工具数。
- 面向 Agent 的返回应有结构化 `status/error/capability/evidence/generation`，并有尺寸/耗时预算。
- 批处理只组合已定义、可取消步骤；非幂等、破坏性和需要用户凭据的步骤仍独立审批。
- stdio bridge 只在 stdout 输出 MCP 协议；与 GUI 服务通过受当前用户 ACL 保护的 IPC 通讯。
- Streamable HTTP 作为后续显式开关：只绑定 loopback，认证、Origin 校验、重放/会话和凭证轮换均按选定 MCP 版本实现；不默认开放局域网。[S9]

### 权限模型

按动作与设备分级，而不只提供全局“允许 MCP”：

- 只读：设备状态、截图、元素、日志列表。
- 有副作用但通常可撤销：点击、滚动、文本、启动 app、修改模拟器位置。
- 高风险/破坏性：安装/卸载、系统设置、清数据、清崩溃记录、创建/删除 AVD、执行项目构建脚本。
- 人工专属：解锁密码、PIN、Apple ID/系统权限对话、支付/验证码等敏感内容。

授权与审批应包含设备身份、动作摘要、有效期和策略来源；超时或拒绝即不执行。人工接管需撤销 Agent 的写入 lease，清空待执行输入并释放触点/按键。连接断开后不自动重放未知结果动作。

### 构建执行与本地安全

- 构建项目本质上可能执行第三方插件和脚本，不能说成沙箱；初次导入建立 trust 状态，MCP 不得绕过。
- 不允许 MCP 提交任意 shell 命令、任意路径或 `adb shell` 原始代码作为常规设备工具。
- 项目路径做规范化与允许边界检查；文件/截图输出要显示目标路径并处理覆盖确认。
- 设备名、serial、UDID、路径、屏幕内容、输入文本、token 不默认写入遥测或一般日志。
- 诊断导出在上传前提供预览、脱敏和用户选择；关闭遥测不能影响本地设备使用。

## 10. UI 与交互复核

### 截图中值得保留的产品结构

- 左侧设备/模拟器列表，区分连接状态和平台。
- 中央设备镜像占主要空间，镜像边缘是稳定 viewport；常用返回/主页/最近任务、截图/录制、键盘等控制在镜像附近。
- 右侧 Inspector 用稳定图标入口切换设置、设备信息、应用、崩溃/诊断、项目/Build & Run、MCP。
- MCP 页包含本机服务状态、适配器配置片段复制、活动调用与多步展开，不强制常驻宽大的活动日志。
- 空状态对 Projects、Crash 等页面使用克制的动作入口；窗口窄时支持 Inspector 折叠。
- 设备健康和输入/画面能力用明确状态，不仅用绿/橙点区分。

### 必须跨平台调整

- 截图是 macOS UI，Windows 需使用 Windows 标题栏、窗口控件、菜单、快捷键和文件对话框惯例；不要一像素不差地复制 macOS chrome。
- 不复制黄色 Free Version/Upgrade 付费提示；目前没有已确认计费系统。
- 示例手机品牌、serial、设备名、应用数据和 MCP 命令只作为视觉占位内容替换。
- 把 Windows 驱动、ADB 冲突、MCP 权限与 build trust 放入有信息密度但可扫描的 Inspector/任务状态里；避免把复杂诊断塞进弹窗。
- 页面在 100%/150%/200% DPI、窄窗和不同语言下测试文字溢出、点击目标尺寸、触摸键盘焦点和镜像遮挡。
- 控制方式用熟悉图标/工具提示；二元设置用开关，模式用分段控制，设备选择用菜单，避免全部做成文字胶囊按钮。

## 11. Build & Run 的统一业务流程

### Android

`导入项目 → 选择信任 → 解析 settings/module/flavor → 解析 Gradle Wrapper → 检查 JDK/SDK/许可 → 构建 → 依据构建模型找到确切 APK/splits/AAB → 选择目标设备 → 安装 → 从 manifest/选择方案解析 launcher → 启动 → 关联 logcat/镜像`

### iOS

`选择 .xcodeproj/.xcworkspace → 解析 scheme/configuration/destination → 检查 Xcode 与 platform runtime → xcodebuild → 解析签名/entitlements/产物 → 部署到所选真机或 Simulator → 启动并关联日志/镜像`

### 公共要求

- 同时支持手动选择与合理默认值；默认值必须可见并可更改。
- 建立任务记录：阶段、准确命令、退出码、耗时、工具版本、选中目标、产物位置。
- 密钥/签名凭据从 macOS Keychain/Windows Credential Manager 等安全介质获取，不进项目文件和日志。
- 用户取消、设备拔出、编译失败与安装失败有不同错误与恢复入口。
- 任务可以终止，但不能误杀共享工具或其他项目任务。
- 避免只把 Build 按钮加到 UI，却没有真实产物解析、目标选择与安装验收。

## 12. 录屏、日志和诊断的真实性边界

- 截图、OCR、视频、设备 AX 与 Android UIAutomator 是不同数据源，响应需要带来源与生成时间。
- Android UIAutomator tree 对游戏/Canvas/WebView 的覆盖有限；无节点不等于空屏。
- iOS 远程 AX 是待验证/版本相关能力；不能默认在所有 iOS runtime 可用。
- 崩溃报告区分应用级异常、系统日志、可读 crash report 和无法访问的数据；非 root/非开发签名不能承诺任意获取系统文件。
- Android crash buffer 清理具破坏性，需单独权限与确认，不作为“读取 crash”副作用。
- Android 视频录制优先从压缩流封装；旋转/尺寸变化可能要求分段。iOS 录制有各自编码、时间戳和屏幕方向适配。不能假定一种 `AVAssetWriter` 实现可跨 Windows/macOS 复用。
- 音频范围未确认。明确之前默认方案只承诺视频；设备音频/麦克风会增加 Android 版本、iOS 采集权限、混音和容器测试工作。
- 截图目录/录屏目录遵循系统用户目录和可配置路径，不跟应用安装目录绑定。
- 活动日志对设备/会话筛选，设上限/轮转/脱敏，不无限缓存视频帧或树快照。

## 13. 主要风险登记

| 风险 | 影响 | 当前状态 | 必需动作 |
|---|---|---|---|
| iOS 私有接口随 OS/Xcode 变化 | Mac 必需范围不能交付或经常损坏 | 高，未验证 | Mac 原型：配对→会话→镜像→触控→AX→Simulator，记录目标 OS 矩阵 |
| iOS 发行/私有 API/辅助二进制策略 | App Store 路径可能不成立，直接分发也有协议/许可审查 | 高，未决 | 先定发行渠道；Apple 条款与依赖许可审查 |
| Windows 媒体 surface 嵌入 | 主体验、覆盖层、DPI 和性能架构可能需重选 | 高，未验证 | Tauri/React + 原生 surface 发行包 Spike |
| ADB server 共存/驱动 | 用户现有 Android 环境冲突或设备无法发现 | 高，未验证 | Android Studio/不同 adb 版本/厂商驱动测试矩阵 |
| IME/中文与输入法 | 用户和 Agent 文本输入不可靠 | 高，未验证 | SDK/UHID/粘贴三路径行为矩阵与可验证结果 |
| 能力接口过度统一 | 虚假承诺或大量特殊分支 | 中高 | capability manifest + 平台扩展接口 |
| Gradle/Xcode 构建任意执行 | 主机代码执行与凭据泄漏 | 高 | 信任闸门、参数约束、日志脱敏、取消与文档 |
| 工具链/模拟器下载体积与代理 | 首次体验慢或无法安装 | 中高 | 使用既有工具链、按需/离线安装和校验 |
| MCP 未授权设备操作 | 点击、安装、构建等错误副作用 | 高 | 传输认证、策略、审批、接管 lease、动作审计 |
| 参考文档逆向推断误差 | 按错误协议假设投入 | 中高 | 所有协议假设标证据级，Spike 可证伪 |
| 目标 OS/OEM 支持未定义 | “支持所有设备”无法验收 | 高，未决 | 用户/产品明确版本和首发机型验证表 |

## 14. 技术验证关卡与工程排序

### Gate A：平台架构 Spike，优先做，禁止以空 UI 代替

**Windows Spike**

- Tauri 主窗中的原生视频 surface、流式解码/录制分叉和交互输入。
- 发行版 WebView2、签名和辅助进程打包。
- 中英 IME、剪贴板策略、焦点/快捷键。
- 与 Android Studio 已运行的 ADB server 共存，不破坏端口转发或设备。
- WHPX 下创建/启动一个官方 AVD，镜像与输入就绪。

**Mac/iOS Spike**

- 在至少一台真实 Mac 上验证目标发行形态。
- 对目标真机版本验证配对、DDI/runtime、媒体、HID、AX；每项记录真机证据和 fallback。
- 用公开 Xcode 工具验证 Simulator 的创建/启动、部署、截图/镜像/输入基线。
- 检查 Apple Developer Program 条款、Mac App Store 限制、直接 notarized distribution 的依赖与辅助程序打包边界。

**通过标准**：端到端最小可交互回路、打包应用成功、退出清理正确、限制准确报告；有可重复步骤与 OS/设备版本记录。任意平台 Spike 失败时先改方案或收敛已确认范围，不带病进入规模实现。

### Gate B：共享域与契约

- 明确模型：Host / PhysicalDevice / Simulator / Transport / Session / Capability / Task / Artifact / Permission / Snapshot / AuditEvent。
- 定义设备身份合并、连接状态机、错误分类、generation/坐标契约。
- 设计 MCP 和 GUI 共用命令服务、工具权限/取消语义。
- Windows/macOS 各有 host adapter，iOS 真机与 Simulator 有不同 device adapter。

### Gate C：核心纵向闭环

先打通 Windows Android 真机和 AVD 的完整 P0 流程；并行开发 Mac/iOS adapter，持续与 Gate A 证据对照。每个功能由 device session API、GUI、MCP、自动化/硬件验证和错误路径一起交付，不先堆 59 个工具。

### Gate D：发布可靠性

- 设备/OEM/Android/Windows/macOS/iOS/Xcode 矩阵。
- ADB/Gradle/Xcode/Simulator/Agent 客户端版本组合。
- 签名、公证/安装器、更新回滚、权限/隐私与许可证清单。
- 睡眠唤醒、USB 拔插、网络变更、长时间投屏、构建取消、日志洪峰。
- 用户支持和诊断包脱敏流程。

## 15. 验收方案

所有以下项目当前都是**待测**。P0 每项至少包括设备连接成功与失败/取消/恢复路径。

### 功能

- 两平台的 Android USB/Wi-Fi、官方 AVD 连接与会话所有权。
- Mac 的 iOS 真机 + Simulator：部署/镜像/输入/AX 或明确降级。
- 截图与视频正确性、时间戳/方向、录制中断与空间不足。
- 应用列表、安装/启动/结束、权限/厂商拒绝诊断。
- Build & Run 的多模块/目标解析与准确设备部署。
- MCP 双向工具调用、审批、人工接管和审计一致性。

### 兼容与系统

- 至少两台 Windows 硬件环境（不同 GPU/显示比例）和两台 Mac（Apple Silicon 基线；Intel 是否支持待决）。
- Android API/OEM 首发清单至少覆盖 Google/AOSP 与主要用户厂商；不得仅凭 AVD 宣称手机兼容。
- Android Studio 运行中、不同 ADB 版本、无线配对和不同厂商驱动。
- iOS 真机与 Simulator 采用明确的版本/设备样本，不以未来版本参数推断当前支持。
- 低 DPI、高 DPI、多屏、休眠、最小化/恢复、GPU reset、断网/断 USB。

### 稳定/安全

- 镜像两小时、连续连接/断开、多个设备并行、日志洪峰。
- 快速旋转/调整窗口、长时间录像、磁盘满、路径权限拒绝、退出时封装。
- 输入队列在接管、断连、取消和设备重启时没有幽灵触摸/按键。
- 项目构建中的恶意/意外脚本、错误路径、取消及子进程归属测试。
- MCP 错误 Origin、无 token、过期 token、重复请求、工具取消与受限设备。
- 安装/升级失败回滚且不丢失本地配置。

### 性能指标设置方法

- 不从 DeviceMCP 截图里的某一台设备 fps 推导产品承诺。
- 投屏目标是画面连续、跟手、没有明显可复现卡顿，不设固定 FPS 下限。
- 先记录测试设备/源内容/分辨率/码率/连接/电源策略，再量测源、接收、解码、呈现 FPS 与帧间隔、丢帧、队列、画面/输入响应、CPU/GPU/内存、长时稳定和录制异常。指标是定位诊断，不可用平均 FPS 否定偶发卡顿。
- 固定基准设备和场景只用于版本回归；问题判定结合用户场景复现，不预写“稳定 60 FPS”或固定延迟承诺。

## 16. 未决产品决策

这些影响支持声明或 P0 范围，当前没有足够用户输入，不应在技术规格中擅自写成定论：

1. **最低宿主版本与架构**：Windows 11 起步还是兼容部分 Windows 10；macOS 最低版本；Intel Mac 是否列入正式支持。建议第一版先按 Windows 11 x64 + Apple Silicon Mac 建验收基线，再根据实测明确扩展范围。
2. **iOS 最低系统版本/正式支持范围**：参考文档覆盖的系统样本不充分；必须以 Spike 实测填版本矩阵。
3. **iOS 私有路线与分发渠道**：外部签名/公证产品还是 Mac App Store 目标；是否接受私有接口带来的维护和渠道风险。技术方案与法律审核需共同决策。
4. **录制音频**：只录屏，还是还需设备声音/麦克风/同步；当前建议首发先承诺屏幕视频，音频另行评估。
5. **第三方 Android 模拟器**：首发只完整管理官方 AVD，还是有明确需支持的具体第三方产品/版本。
6. **MCP 首发客户端**：最少要验收的 Codex、Claude Code、其他 MCP Host 及其传输要求。支持面由互操作测试确认。
7. **首发 Android OEM/OS 测试矩阵**：建议先列真实用户设备和测试设备，不声称所有 Android 设备。
8. **分发及自动更新**：Windows MSI/NSIS/MSIX 或企业分发；Mac DMG/PKG 和更新机制；可影响签名、辅助程序、环境检测。

## 17. 本轮实做与未做

- 已读取两份本地 DeviceMCP HTML、架构图 B2/B3/B4/B6 等相关节点和七张截图。
- 已在 Windows 专项复核基础上做全局一致性复查。
- 已核对 Apple 的 Xcode 工具链/设备运行说明、Apple Developer 条款/分发指南，以及 scrcpy 上游协议/键盘/录制资料。Xcode 的 `xcodebuild`、`devicectl`、`simctl` 需要安装并选定 Xcode；Apple 说明 Simulator 并不等价于真机。[S1][S5]
- 未在 Windows 上连接或操作设备、安装 OEM 驱动、构建 AVD、运行 Gradle/Xcode 项目或测量视频。
- 当前工作区没有应用实现；没有 Mac 实机可用证据。iOS 私有链路未验证。
- 因用户要求做方案复核，本文件不是开始实现的许可，也不是已完成的正式产品规格。

## 18. 复核后的建议方向

1. 保留“Windows-first 的跨平台设备控制台 + 本地 MCP”。
2. 保留 Tauri + React + Rust 作为候选，待原生媒体/打包 Spike 通过才冻结。
3. 把 Android 设备能力做成共享协议层；设备类型与 OS 能力声明明确区分，避免强行同构。
4. Windows 先完成 Android 真机/官方 AVD 的体验与发布可靠性，同时给 Mac iOS 私有路线设早期 Go/No-Go Gate。
5. iOS CoreDevice/HID/media/AX 和 Simulator 各自独立验收，任何一项不可用都报告准确降级，不用轮询截图冒充实时全功能。
6. 首发以 Android/Xcode 构建闭环、基础感知、截图/视频、MCP 权限与接管为核心；扩展功能逐项通过兼容和风险审查。
7. 正式实现前，先处理第 16 节的发布、OS、音频、模拟器和客户端决策，并把这份复核转化成经用户审阅的设计规格与实现计划。

## 19. 资料索引

以下链接为本次查阅的上游/官方材料。主分支文档会变化；实现时要固定依赖版本、commit、校验值和协议版本。

- [S1] Apple Xcode Command Line Tool Reference：`xcodebuild`、`devicectl`、`simctl`。  
  `https://developer.apple.com/documentation/xcode/xcode-command-line-tool-reference`
- [S2] Android OEM USB Drivers。  
  `https://developer.android.com/studio/run/oem-usb`
- [S3] scrcpy Developer Documentation：客户端/server 结构、内部协议、录制分支与匹配版本。  
  `https://github.com/Genymobile/scrcpy/blob/master/doc/develop.md`
- [S4] Android Emulator Hardware Acceleration：Windows WHPX 与 AEHD 日期。  
  `https://developer.android.com/studio/run/emulator-acceleration`
- [S5] Apple：在模拟器或物理设备运行应用及其差异。  
  `https://developer.apple.com/documentation/xcode/building-and-running-an-app`
- [S6] Apple Developer Program License Agreement：公开/私有 API 与可执行代码限制。  
  `https://developer.apple.com/support/terms/apple-developer-program-license-agreement/`
- [S7] Apple App Review Guidelines：Mac App Store 沙盒、打包、启动和依赖要求。  
  `https://developer.apple.com/app-store/review/guidelines/`
- [S8] Apple notarization：站外 macOS 分发与公证边界。  
  `https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution`
- [S9] MCP Transports：stdio 与 Streamable HTTP。  
  `https://modelcontextprotocol.io/specification/2025-11-25/basic/transports`
