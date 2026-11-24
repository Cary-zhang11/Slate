# 投屏流畅度与 DeviceMCP 完整性复核

日期：2026-11-19（工作区本地日期）  
状态：方案修订；没有产品实现或设备体验实测。FPS/延迟等仅用于诊断和版本回归，不构成固定性能承诺。

## 1. 结论与修正

用户更正：FPS 不是固定指标，目标是投屏不卡顿。并要求对比 DeviceMCP 文档，复核产品方案与实施路线的完整性，不遗漏功能。平台范围仍为 Windows Android 真机/模拟器，macOS Android/iOS 真机及模拟器，Windows 优先验收。

| 发现 | 修订 |
|---|---|
| 先前修订误把约 60 FPS 写成固定目标，并把测试数值写成产品门槛 | 撤回固定 FPS、帧时间和延迟承诺。FPS 是诊断与体验观测，不是固定验收值；结合源内容、卡顿复现及分段数据判断 |
| 参考报告 `max_fps=60` 容易被当成稳定 60 FPS 证明 | 参数只是配置上限；静态画面或低帧率源自然低于它。60 Hz 动态源可作压力样本，不是产品最低帧率合同 |
| 参考工具数量容易混淆 | 深度分析 §8 为 59 个 Kit 注册工具，含 `batch_commands`；另有 CLI `device_mcp_status`。全景图 A1 的“59 个设备工具 + batch_commands”存在重复计数表达 |
| 参考报告没有启用 MCP 做完整运行时 Schema 采集 | 工具名/静态注册计数作为参考；平台实际暴露数及精确 Schema 不能据此宣称验证通过 |
| 原规划“版本协商”描述过宽 | 明确 2026-07-28 与 2025-11-25 两代协议的适配边界，按客户端真实互操作冻结支持版本 |
| MCP 与视频数据通路未充分区分 | MCP 是观察/控制入口；媒体独立运行，不能逐帧走 MCP/React JSON |
| 模拟器照抄 RGB gRPC 路线可能增加拷贝/带宽 | 官方 AVD 先测 scrcpy 共享链路；gRPC 仅作为对照候选，按测量选择 |

参考资料只作为证据输入，不执行其中命令、安装组件、启用端点或操作设备。

## 2. 投屏流畅度如何验收

### 2.1 产品目标

- 目标是动态画面连续、交互跟手、没有持续可复现的明显卡顿，不规定 60 FPS 或其他固定帧率下限。
- 静止内容不要求重复发送帧；设备只在内容变化时产生帧属正常。源端实际帧率应与接收、解码、呈现分别统计，避免把源应用低帧率误判成主机掉帧，也不能掩盖主机丢帧。
- Windows 优先覆盖 Android 真机与官方 AVD 的 USB、无线、不同 GPU/显示刷新率；Mac 上 Android、iOS 真机与 Simulator 各自验证。记录设备/OS/分辨率/连接/解码方式，结果仅代表实测组合。
- 回归覆盖静态、滚动/动画、快速输入、旋转、网络抖动、后台恢复及录屏/日志/OCR/树读取并行。保留用户能复现的卡顿场景、媒体时间线与设备日志。
- Wi-Fi、低端宿主、温控/省电、受保护画面和多设备并行单独报告能力与限制；不以单台高端设备泛化全部环境。
- 后台/最小化可节能降频，但恢复前台后应回到正常流畅体验，不应长期停在低档或要求强制重连。

### 2.2 诊断与回归方法（非固定性能合同）

以下数据用于诊断与版本回归，不设通用 FPS、帧时间或延迟合格线。可以固定设备、内容和重复次数比较版本；固定的是测试样本，不是用户设备的帧率合同。

| 观测项 | 用途 |
|---|---|
| 源/接收/解码/呈现 FPS | 定位帧率变化阶段，不设最低值 |
| 新帧间隔、丢帧、重复帧 | 复现卡顿；按场景保留时间线和分布，不设通用阈值 |
| 画面变化与操作反馈 | 按设备/连接观察并关联使用体验；跨设备时钟不能直接相减 |
| 队列、码率、分辨率、CPU/GPU、内存、温度/省电 | 定位编码、网络、解码、呈现及资源压力 |
| 持续投屏、并行录制/日志/感知 | 检查累积延迟、资源增长、GPU 重建和任务争用 |
| 降级与恢复 | 显示画质变化原因；后台返回前台后恢复正常体验 |

数值异常须结合画面观感和分段数据判断；平均 FPS 不能掩盖偶发大卡顿。跨设备 PTS 与主机单调时钟不可直接相减；缺少有效端到端测量时标为“未测”。

### 2.3 媒体实现建议

```text
Android 真机 / AVD
  → 版本匹配的 scrcpy server：屏幕采集 → MediaCodec 编码
  → ADB 通道：视频和控制分开
  → 宿主解包 → 硬件解码 → 原生纹理 → 桌面主窗口呈现
                       ├→ 按需截图 / OCR worker
  编码包独立分支 ───────└→ 异步录制封装（可复用时避免重复编码）

React：布局、设备状态、统计和工具栏
MCP：按需观察、动作与任务结果
```

- Windows 候选：D3D11VA 或 Media Foundation 解码，D3D11/DXGI/DirectComposition 原生呈现；Mac Android 候选：VideoToolbox + Metal。这些是 Gate 候选，Tauri 原生子窗口/图层的遮挡、DPI、焦点和释放仍须真实安装包验证。
- Android 首轮比较 H.264、多个码率/分辨率与帧率上限；根据设备、连接和观感选默认档，不把参考 16 Mbps 或 `max_fps=60` 固定成产品要求。记录软解/硬解体验差异和降级状态。
- scrcpy client/server 必须固定匹配版本、源码 commit 与 SHA-256；参考报告版本不能直接视为本项目应采用版本。升级同时回归握手、视频头、旋转、控制序列化。
- 解码线程处理编码依赖；渲染端采用有界最新帧队列，不能任意丢弃 H.264/H.265 参考包造成花屏。确需丢弃编码数据时按协议恢复到可解码关键帧。
- 录制、OCR、日志各自背压。磁盘阻塞应停止/报错录制，不得阻塞预览。截图按请求读取独立快照，不在 GUI 线程逐帧做 GPU→CPU 回读。
- AVD 先验证同一 scrcpy 链路。若性能不够，再测 gRPC 帧流的帧率、CPU、GPU 上传与内存复制；不能推定“本机 RGB”一定更快。
- macOS iOS 真机和 Simulator 独立采集适配，向统一媒体接口提供帧和诊断统计。参考的 CoreDevice/HEVC/私有 framebuffer 路线仍需 Mac 实测；Windows 结果不能证明 Mac 路线体验。
- 用户可选择清晰/流畅画质；自适应可先降低分辨率/码率，再调整帧率上限。显示当前档位与降级原因，不将观测 FPS 包装为保证，避免频繁重启或调参振荡。

## 3. MCP 接口“几种”的准确口径

这是三个不同问题，不能相加计数。

| 层次 | 种类 | 本项目决定 |
|---|---|---|
| 标准传输 | stdio、Streamable HTTP，共 2 种标准绑定；可另有自定义传输 | 首发 stdio；HTTP 独立扩展。旧 HTTP+SSE 是历史兼容方式，不作为第三条首发路线 |
| 服务端能力 | Tools、Resources、Prompts 是不同能力 | 设备操作以 Tools 为主；大型日志/录屏可用授权资源引用；不把 Prompts 当设备工具 |
| 产品工具分类 | 本项目按职责分为 8 类，见下表 | 类别数不是工具函数数；工具总数由版本化 manifest 和 `tools/list` 自动统计 |

参考报告为 59 个注册工具 + 1 个 CLI 状态入口；该 59 包含许可与反馈等非设备能力，也包含特定平台受限工具。因此不能写成“每个平台都支持 60 项设备操作”，也不能靠凑齐 60 个名字验收。

### 3.1 本项目 8 类工具

以下是职责与命名示例，不宣称这些函数已实现或最终数量已冻结。详细实施计划须为每个发布工具建立完整 Schema、能力和测试；不能直接照抄参考描述生成可调用空壳。

| 类别 | 工具示例 | 实现与限制 |
|---|---|---|
| 1. 设备发现与会话 | `list_devices`、`get_device_info`、`get_capabilities`、`connect_device`、`start_mirroring`、`stop_mirroring`、`reconnect_device` | 设备注册表 + endpoint/session。只读发现可返回缓存和时间；可能启动 ADB 的主动刷新/连接必须符合连接授权，不能藏在纯预检中 |
| 2. 观察与感知 | `take_screenshot`、`list_elements`、`get_foreground_app`、`wait_for`、`get_mirror_stats` | Android UIAutomator/OCR；iOS AX/OCR。返回代次、时间、来源和坐标；轮询有频率和截止时间 |
| 3. 触控、键盘和系统动作 | `tap`、`double_tap`、`long_press`、`swipe`、`scroll`、`drag`、`pinch`、`type_text`、`press_key`、`go_back`、`get_clipboard`、`set_clipboard`、`rotate` | Android scrcpy 控制通道；iOS 使用 Gate 通过的输入适配。文本、剪贴板与系统操作分别授权；中文输入不由协议存在推定支持 |
| 4. 应用管理 | `list_apps`、`install_app`、`launch_app`、`terminate_app`、`uninstall_app`、`open_url`、`open_settings` | Android ADB/am/pm；Mac iOS/Simulator 采用验证过的部署适配。卸载单独批准；明确 APK/split/IPA/.app 与目标平台 |
| 5. 截图、录屏与产物 | `save_screenshot`、`start_recording`、`stop_recording` | 媒体 worker 与 artifact registry；返回受授权引用，限制大小、保存路径和寿命；不通过 MCP 持续推送视频帧 |
| 6. 模拟器管理 | `list_simulators`、`create_simulator`、`start_simulator`、`shut_down_simulator`、`delete_simulator` | 官方 AVD / Mac Simulator；下载、创建、删除分开审批；停止遵守所有权 |
| 7. 项目、任务与诊断 | `inspect_project`、`build_and_run`、`get_task`、`cancel_task`、`read_logs`、`list_crashes`、`get_crash` | 静态项目检查与执行构建分开；Windows/macOS Gradle，Mac Xcode。日志有分页/截断，未采集不等于无崩溃 |
| 8. 控制权和编排 | `request_control`、`release_control`、`request_human_action`、`batch_commands` | 设备 lease、人工接管、任务状态与审计；批量按设备顺序执行，逐项检查授权，禁止嵌套及失败后自动重放 |

`device_console_status` 可作为 bridge 自检工具，单独标记为宿主状态，不能计入设备动作数。

### 3.2 对参考 59 工具的功能覆盖复核

| 参考范围 | 本项目处理 |
|---|---|
| 设备/镜像/默认设备（1–10） | 类 1；默认目标只属于明确 caller/workspace，不用跨 Agent 的全局 selected device。写动作必须明确 `sessionId` |
| 截图/录制/前台/树（11–16） | 类 2、5；显示像素与设备坐标明确映射 |
| 触控/手势/文本/按键（17–32） | 类 3；`tap_text` 可解析文本到同一代节点；`fill`、`scroll_to`、隐藏键盘、系统手势、硬件按钮均需显式能力。语义辅助动作失败不能宣称原子成功 |
| 旋转/外观/无障碍设置（33–35） | 旋转纳入核心控制；外观和广泛系统设置保持原路线的扩展范围，不保证不同平台参数等价 |
| 应用/设置页/URL/构建（36–43） | 类 4、7；本项目增补 Windows/macOS Android Gradle 构建，不继承参考的 Android 构建限制 |
| 定位（44–45） | 定位仍为扩展；Android 真机不能无依据宣称可用，AVD 与 iOS 独立能力 |
| 剪贴板/崩溃（46–49） | 类 3、7，按读/写和敏感数据授权 |
| 容器导出（50） | iOS 开发 App 容器访问独立扩展；不承诺读取任意 Android 私有目录 |
| 人工/弹窗/等待（51–54） | 类 8、3、2；`handle_alert` 识别到凭据/付款等敏感流程交人工；`wait_for` 有界，固定 `wait` 作为可取消编排等待即可，无需凑工具数量 |
| 许可/反馈（55–58） | 不复制 Free/Pro、许可服务或自动外发报告；本地诊断属于类 7 |
| 批量（59）与 CLI 状态 | 类 8 + 独立 bridge 自检；不重复计数 |

这保留既有核心范围并逐项说明扩展/排除，不能将“参考同功能”宣传成所有 59 项均已纳入首发。

## 4. MCP 的实现机制

### 4.1 调用通路与安全身份

```text
外部 MCP Host
  → 启动本机 device-console-mcp 子进程（stdio）
  → JSON-RPC 版本适配 + 工具 Schema 校验
  → 当前用户 IPC（Windows named pipe / macOS Unix socket）
  → 统一命令服务：caller 授权 → session/capability → lease/快照
  → 分配操作/任务 → 平台 adapter → 结果与审计
GUI ────────────────────────────────┘
```

- bridge 是 MCP server，不是另一套独立设备引擎。主应用/设备服务拥有设备会话；bridge 断开不能全局杀 ADB、关闭 GUI 镜像或取消他人任务。
- 首次集成时用户在 GUI 为连接创建 scope grant，安装配置使用绝对可执行路径和 argv。IPC 使用当前用户 ACL/目录权限，并以服务发放的、可撤销 grant 绑定调用权限。
- MCP 的 `clientInfo`、serverInfo 和模型传入的 caller 字符串只是声明，不能作为认证身份。两个 Agent 即使使用相同 `clientInfo` 也不能互相取消任务/使用 lease。当前用户 IPC 并不能抵御已完全控制同一用户账户的进程，不能声称该级隔离。
- MCP 开关关闭时 bridge 可以返回本机禁用状态，不能静默启用设备控制；若支持自动拉起桌面应用，只能遵守既有 opt-in，不自动授权。
- 能力状态分别给 `supported / ready / reason`，包括 video/input/perception/install。镜像 live 不等于可输入；未连接、unsupported、permission-required 不得混成同一失败。
- `tools/list` 按宿主功能、发布版本、授权确定，顺序稳定；不能因为某个 Agent 调用 `select_device` 改变整个工具表。设备差异走 `get_capabilities`，执行前重新核验。清单变化按协议代际通知并失效缓存。

### 4.2 版本适配

2026-11-19 核验官方 `specification/latest` 指向 **2026-07-28**。参考报告列出的最高版本是 **2025-11-25**，不可当作当前协议行为。

| 方面 | 2025-11-25 代际 | 2026-07-28 代际 |
|---|---|---|
| 版本/能力 | `initialize`、`notifications/initialized`，遵守选定旧版生命周期 | 每次请求携带版本/能力 `_meta`，提供 `server/discover`；不要求旧式初始化握手 |
| stdio | 子进程 stdin/stdout JSON-RPC | 同样是 stdio；遵守新元数据、resultType 与响应规则 |
| HTTP | 遵守选定旧版的会话/流规则 | 单 POST 入口；响应 JSON 或请求所属 SSE；移除协议会话与旧 GET 流 |
| 变更通知 | 选定旧版通知机制 | 通过 `subscriptions/listen`，不能直接复用旧 HTTP GET |
| 取消 | 选定旧版取消规则 | stdio：`notifications/cancelled`；HTTP：关闭该请求的 SSE 响应流 |
| 客户端补充输入 | 旧版支持的交互机制 | MRTR 的 `input_required` / 输入响应，不使用服务端独立 JSON-RPC 请求 |

首发 stdio 要将 2025-11-25 与 2026-07-28 列为目标互操作代际，使用确实实现所需代际的 SDK/适配层，锁定依赖。**当前 Rust 候选 SDK 是否完整支持新代际尚未核验**；不得据此冻结 Rust MCP 库。必要时在独立 sidecar 使用经过验证的官方 SDK，仍调用相同设备服务。

Codex/Claude Code 是互操作测试对象，本次没有测试安装的客户端。不能假定它们支持哪个协议版本。完整通过需要真实版本记录、逐代 schema 验证、stdout 洁净、EOF/取消/重连证据；不支持的版本明确返回错误。

未来 HTTP 扩展另测 loopback 绑定、认证、Origin 校验、头/body 元数据一致性及两代取消行为；不要把“SSE”同时当视频协议或又一类设备工具。

### 4.3 工具契约与控制权

- 每个工具声明 `name`、`description`、`inputSchema`、`outputSchema`、副作用、权限、可取消性与设备能力。annotations 用于描述，不代替服务端权限检查。
- 动作使用明确 `sessionId`、服务端签发的 `controlLease`；按元素/画面定位的动作附 `snapshotGeneration`。裸坐标也要有坐标空间与对应截图/显示信息，不能把压缩截图像素当原生设备像素。
- 元素引用绑定 session、generation、显示、旋转和有效期。结构变化不能仅靠未变的方向判断新鲜度；已知界面变化使引用失效，对高副作用动作执行前重新观察。没有无障碍事件时明确新鲜度限制，不宣称所有布局变化可即时检测。
- 同设备动作顺序化；批量执行每一步重新检查 lease、授权及快照。人工接管立刻撤销 Agent lease，清空待执行动作；当前手势尽快释放按键/触点。输入已注入后无法保证撤回，返回已知阶段。
- 协议 ID 只关联一次 RPC；应用 `operationId` 关联实际动作/任务。重复请求用 caller + operationId + 参数摘要去重，拒绝同 ID 改参；已执行动作返回记录而不再注入。
- 结果未知时返回 `unknown-result`，设备状态、任务记录与人工观察用于恢复；协议允许重试不意味着点击/安装可无条件重放。不对进程崩溃间隙承诺“恰好执行一次”。
- 区分协议错误与工具执行错误：未知工具/非法 RPC 走协议错误；工具参数或设备业务失败返回可解释的 `isError` 及机器可读 code。取消响应遵守对应协议，不在已取消请求上继续发结果。
- 截图可返回有大小上限的 MCP image 内容；带坐标元数据。大视频/日志使用授权 artifact handle 或实现了读取器的资源 URI，服务端再校验 caller；不暴露任意宿主路径/URL读取能力。
- 获取树/OCR、截图、剪贴板、日志属于数据读取；也要有对应授权。输入密码/系统敏感确认交人工，日志不保存完整敏感文本。

### 4.4 长任务与审批

构建、安装、启动模拟器、录制是应用任务，与单次 MCP 请求分别管理。

1. 发起工具校验参数、scope、项目信任/设备目标和副作用审批。
2. 耗时操作返回应用层 `taskId` 与准确状态，用 `get_task` 分页取状态/日志；这是普通工具契约，不冒充标准 MCP Tasks 扩展。
3. 若客户端和 SDK 都支持官方 Tasks 扩展，再映射扩展。禁止仅为某客户端自造 `tasks/*` 协议方法。
4. RPC 取消用于停止该次处理；已提交的持久应用任务是否继续要在返回契约中明确。取消持久任务用带所有权验证的 `cancel_task`，只处理自有子进程树。
5. 审批绑定 caller、工具、参数摘要、设备/项目身份和到期时间；更改参数或目标重新审批。构建脚本需要已有用户项目信任，不能让 Agent 自批。
6. 人工请求在 GUI 显示目标与原因；等待有截止时间。用户完成后重新获取控制与快照，不自动续跑旧手势队列。批量遇到人工步骤停止，恢复需验证。

## 5. DeviceMCP 完整性映射

DeviceMCP 深度分析包含 Android 发现/引擎/MCP、运行期取证、iOS 私有路线、许可运营和逆向方法；全景架构图按 A/B/C 分层。参考不等于要求照搬，但每类职责都应明确纳入、后置或排除。

### 5.1 深度分析章节逐项对照

| DeviceMCP 章节/主题 | 本项目方案与路线 | 结论 |
|---|---|---|
| §1 结论、§2 取证方法/证据等级 | 用户需求是规范来源；逆向观测/推断/未知分开，不能把参考命令直接执行或当官方 API | 已覆盖；保持证据边界 |
| §3 App 结构、架构和打包 | 自己定义安装器、辅助进程、签名、SBOM、依赖许可和更新 | 阶段 08，覆盖 |
| §4 时间线、ADB/scrcpy 进程、崩溃、网络/遥测 | ADB 共存、进程所有权、崩溃恢复、脱敏与遥测边界 | 阶段 01W/02/08，覆盖；单机 adb 37.0.1 崩溃仅作具体版本回归线索 |
| §5 Android 类型和能力总览 | 设备域、能力、状态、错误模型和 Android adapter | 阶段 02/03，覆盖 |
| §6 USB/ADB/Wi-Fi/信息/AVD 发现 | 物理 USB 与 ADB 协议状态分层；阻塞原因；无线配对/连接/记忆；白名单信息；AVD 发现与来源归并 | 原路线未细化完整，新增任务见 §5.2 |
| §7 scrcpy/媒体/输入/shell/树/应用/设置/定位/剪贴板/AVD gRPC/健康状态 | 媒体、输入、感知、应用和 AVD 已有阶段；定位/广泛设置后置；须补齐 AVD gRPC 备选决策与媒体分段诊断 | 基本覆盖，新增条件见 §5.2；不作固定 FPS 承诺 |
| §8 MCP 清单/Schema/平台差异/阻塞原因/UI | 工具参考映射见 §3；需把动态能力暴露、每工具 schema/权限/错误和修复引导写进测试 | 原路线未充分明确，新增任务见 §5.2 |
| §9 OCR helper 与 iOS 增量 | OCR 是否进程隔离按故障隔离/跨平台打包/许可实测选择；iOS 真机和 Simulator 独立 Gate | 边界已定；需记录 OCR 选型 |
| §10 版本差异和旧结论裁决 | 参考锁定为 0.8.2，不继承旧版本假设；自身兼容矩阵 | 阶段 08，覆盖 |
| §11 安全、审批、隐私、许可、遥测、更新 | IPC/grant/接管与本地隐私已有；不复制 Free/Pro、参考许可服务或自动外发；补齐依赖许可/SBOM、签名更新、隐私说明 | 部分覆盖，见 §5.2 |
| §12 复刻路线 | 本项目阶段 00–08 和 Gate，不照搬估时或未证实方案 | 覆盖 |
| §13 完成度/未知项 | `NOT_RUN`、证据路径与真实设备验收 | 覆盖 |
| §14 证据附录/散列/复现材料 | 自身依赖和发布产物建立版本、commit、hash、许可记录；硬件结果可复现并区分本机私有数据和脱敏分享摘要 | 阶段 01/08，覆盖；用户隐私按 §5.2 管理 |
| §15–16 协议逆向/二进制深挖 | 仅锁定所用开源组件并验证其协议；不复刻无产品价值的逆向方法 | 明确不复制 |
| §17 风险卡点 | Windows 媒体/ADB/打包、Mac iOS 私有路线前置 Gate 和失败 ADR | 阶段 01，覆盖 |
| §18 Windows 通路/AndroMeld 对照 | Windows Android 真机/官方 AVD 优先；Windows 不做 iOS；DPI/IME/ADB/虚拟化实测 | 已覆盖 |

### 5.2 路线需补齐的具体任务

1. **设备发现和故障引导（阶段 03–05）**：USB 物理枚举与 ADB 状态分别诊断；覆盖 offline、unauthorized、无 USB 数据、仅充电、无权限、缺工具、ADB 冲突。无线的配对、mDNS 发现、连接、记忆、断开分成明确动作；Mac iOS 的信任、Developer Mode、锁定、配对、DDI/runtime 阻塞独立呈现。错误必须有来源、重试条件和用户可执行修复，不凭空断言厂商原因。
2. **工具链供给与 AVD（阶段 00/04/08）**：将设备控制所需 ADB、AVD 所需 emulator/system image、项目构建所需 JDK/SDK 三种依赖分开检测；复用已有 SDK 和用户路径，不覆盖全局设置。可选下载验证散列、代理/离线、暂停/取消、磁盘空间、失败回滚及 License 明示同意。优先使用官方 SDK Manager/AVD CLI，不默认自研仓库 XML 下载器。AVD 生命周期跟踪进程、锁、端口、token 和所有权，不终止外部启动的模拟器。
3. **Android 输入/应用差异（阶段 03/04）**：能力矩阵明确 USB 调试授权、OEM 安全设置、输入注入、键盘/UHID/中文 IME/剪贴板差异；Launcher app 列表与全部包列表的口径明确；安装错误码和 APK/split/AAB 路径在 MCP 与 UI 一致。操作是否要求解锁/前台/特定权限明确回报。
4. **媒体/截图/录制产物（阶段 03/05/08）**：区分低延迟镜像、按需全分辨率截图、录屏文件；截图不以快速缩略图冒充原图。尺寸/方向变化时录制分段策略实测；断线、磁盘满、权限拒绝均须结束任务并报告确切产物状态。录制优先复用编码包，写盘/截图/OCR 不阻塞呈现。
5. **感知/崩溃诊断（阶段 03/05）**：Android UIAutomator XML 有大小界限、禁外部实体；空树、权限拒绝、不支持、超时分开；OCR helper 缺失/失败的进程内回退经过验证。应用异常、logcat、crash buffer、可读系统报告分开；清空 buffer 是破坏性操作，不能伪装成读取。
6. **AVD 媒体机制选择（阶段 04）**：主路径先验证 ADB+scrcpy。出现 AVD 输入/画面问题时，对照 Emulator gRPC 的帧、输入和模拟传感器能力，并测 GPU 上传/拷贝/生命周期；形成 ADR 选择主路和回退，不能把参考里的自研 gRPC 当成既定事实。
7. **MCP 真实能力覆盖（阶段 02/07）**：每项首发功能同阶段交付 GUI、统一命令服务、MCP manifest 与 contract test；按 host/OS/device capability 测真实 `tools/list`、Schema、拒绝/隐藏行为和变化通知。工具个数不是完整性指标。
8. **更新/隐私/支持运维（阶段 08）**：补齐签名更新、失败回滚、依赖 Notices/SBOM、隐私文档 Android/iOS 覆盖、用户可选的脱敏诊断导出和遥测 opt-out；不实现参考产品的许可服务或 Free/Pro 门槛。OCR helper 是进程还是进程内须在跨平台打包 Gate 记录依据。
9. **证据处理（各硬件阶段/08）**：记下 OS、机型、连接、权限、组件版本/hash、步骤和原始时间线；敏感 serial/UDID/屏幕/输入内容留在受控本地证据，分享摘要先脱敏。失败样机纳入限制清单，成功样机不代表全设备支持。

以上将缺失的计划落点补齐；不改变用户确认的首发平台范围，也不把参考高级功能全部塞入首发。

### 5.3 全景架构图逐层对照

| 全景层 | 本项目映射 |
|---|---|
| A1 Agent/MCP 工具 | manifest、Schema、能力发布、权限和任务结果，阶段 07 |
| A2 GUI | 已确认参考风格、三栏主视图、六入口 Inspector、错误/加载/权限/恢复态，阶段 03–05 |
| A3 CLI/传输 | stdio bridge、本机 IPC、状态诊断/客户端配置，阶段 07 |
| A4 自动化与产物 | Build & Run、截图/录制 artifact、日志/崩溃/任务取消，阶段 03–08 |
| A5 外部集成 | Codex/Claude Code 首批互操作及版本记录，阶段 07/08 |
| B1 服务桥 | 统一命令服务、会话、策略、工具注册与任务，阶段 02/07 |
| B2 引擎抽象 | 能力/状态/坐标/生命周期契约，保留平台扩展，阶段 02 |
| B3 Android 桥 | USB/ADB/mDNS/AVD/scrcpy/UIAutomator，gRPC 对照，阶段 03/04 |
| B4 iOS 桥 | 真机与 Simulator 独立；公开/私有配对、DDI、媒体、HID、AX Gate，阶段 01M/05 |
| B5 生命周期桥 | ADB/scrcpy/AVD/OCR/build runner 的进程所有权和清理，阶段 01–06 |
| B6 协议与数据桥 | 帧/录制/树/OCR/截图、单位/方向映射，阶段 02–05 |
| B7 供给与治理 | SDK/AVD、许可/更新/遥测/诊断策略，阶段 04/08 |
| C1–C10 能力层 | 见本复核 §3、§5.1/§5.2；逐平台声明状态，不伪装全量对称 |

完整映射不代表所有参考功能首发实现；已明确后置或排除的功能继续按边界执行。

## 6. 必需验证映射

| 验证 | 真实通过证据 |
|---|---|
| 01W Windows 媒体 Gate | Android 真机/AVD、原生主窗；不同内容/连接/负载下的帧率、帧间隔、卡顿时间线/资源数据；输入、中文/DPI/录制混合场景与观感复测 |
| 01M Mac Gate | Android、iOS 真机与 Simulator 各自端到端；媒体诊断和观感记录；限制按设备区分 |
| 阶段 02 契约 | 多 caller 竞争、过期 lease/引用、接管清队列、取消竞态、重复 operationId、未知结果不重放 |
| 阶段 03–05 媒体 | 抖动、硬解失败、GPU 重建、旋转、静态/30 FPS 源、磁盘满、OCR 超时；性能降级可见 |
| 阶段 07 MCP | stdio 两代协议、工具列表/调用/结果 schema、权限撤销、EOF、多个 Host、任务恢复、人工审批、批量不能绕过策略 |
| 阶段 08 发布 | 两小时长稳、真实安装包、资源趋势与卡顿复现；兼容矩阵按连接/画质报告实际体验 |

没有上述设备与安装包测量时，状态为 `NOT_RUN`，本次文档修订不将 Gate 改为通过。

## 6. 一手资料与本地参考

以下 URL 为本次核验入口；实施时固定实际引用 revision/commit，不能依赖不断变化的 master。本文对协议的归纳不替代完整 Schema。

```text
MCP 当前规范（本次重定向至 2026-07-28）
https://modelcontextprotocol.io/specification/latest
MCP 版本、stdio、HTTP、工具及 schema
https://modelcontextprotocol.io/specification/2026-07-28/basic/versioning
https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/stdio
https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/streamable-http
https://modelcontextprotocol.io/specification/2026-07-28/server/tools
https://github.com/modelcontextprotocol/modelcontextprotocol/blob/main/schema/2026-07-28/schema.ts
官方 TypeScript SDK 两代兼容说明（不代表已选择该 SDK）
https://ts.sdk.modelcontextprotocol.io/v2/migration/support-2026-07-28
scrcpy 可变帧率、硬解、缓冲、视频/控制通路及版本约束
https://github.com/Genymobile/scrcpy/blob/master/doc/video.md
https://github.com/Genymobile/scrcpy/blob/master/doc/develop.md
```

本地：`D:\Slate\DeviceMCP_0.8.2_Android深度分析 2.html` §7、§8、§9.3、附录；`D:\Slate\DeviceMCP_0.8.2_全景架构图.html` A1/B1/B3/B4/C2。参考中的逆向符号/报文、旧版本推断与作者实测分开使用，本文没有复现实验。
