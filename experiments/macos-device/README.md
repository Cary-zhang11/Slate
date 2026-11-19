# macOS Gate 硬件验收矩阵

日期：2026-11-19

当前状态：`NOT_RUN`。当前无 Mac，尚未执行任何 macOS、Android 或 iOS 硬件验收；本文仅提供待执行的矩阵、步骤与证据模板。

## 1. 依据、范围与状态规则

依据：

- [Device Console 规划基线](../../docs/superpowers/specs/2026-11-19-device-console-planning-baseline.md)，重点为 §2、§3、§5、§6、§7。
- [macOS Android and iOS Feasibility Gate](../../docs/superpowers/plans/2026-11-19-macos-device-gate.md)，对应 M0–M5。

DeviceMCP 文档只作参考。其逆向推断、私有协议、版本、命令和性能数字均不构成实现指令或兼容性证据。本矩阵不冻结 React/TypeScript/Tauri/Rust 等候选技术栈，也不承诺未经测试的 API。

本次仅新增此 README；不安装依赖、不接受许可、不改变系统配置、不连接或枚举设备、不启动 ADB server、AVD 或 Simulator，不构建、签名、采集屏幕或操作设备。下文是未来有条件执行的验收清单，不是本次执行记录。

| 状态 | 含义 |
|---|---|
| `NOT_RUN` | 尚未执行；当前全部能力均为此状态，原因统一为无 Mac、无直接实测证据 |
| `PASS` | 未来仅对已记录版本、目标、通道、能力及场景，依据直接证据判定通过 |
| `FAIL` | 未来实际运行后观察到不满足要求，保留复现与失败证据 |
| `BLOCKED` | 未来准备或执行时确认具体前置阻塞，记录阻塞、责任边界和恢复动作 |

当前“无 Mac”记录为未执行原因，不将文档准备完成计为能力通过。未来不适用的子项必须说明理由及替代验收要求，不能用“不适用”掩盖必需工作流缺失。版本未采集时写“未采集”，不得猜测最低版本或支持范围。

## 2. 独立目标与硬件样本

| 目标编号 | 独立验收对象 | 样本与记录要求 | 当前结果 |
|---|---|---|---|
| AND-P | macOS + Android 真机 | 指定真机；USB、无线配对、无线连接分开留证；型号、Android/API、连接通道独立记录 | `NOT_RUN` |
| AND-A | macOS + 官方 Android AVD | 镜像/API/ABI、AVD 配置及宿主架构；创建、启动、停止与复用已有实例分别记录 | `NOT_RUN` |
| IOS-P | macOS + iOS 真机 | iPhone、iPad 分别建子记录；型号、系统、信任、配对、Developer Mode、部署与签名条件独立记录 | `NOT_RUN` |
| SIM-P | macOS + iPhone Simulator | 具体设备类型、runtime、架构及 Xcode 组合，独立完整运行 | `NOT_RUN` |
| SIM-T | macOS + iPad Simulator | 具体设备类型、runtime、架构及 Xcode 组合；平板尺寸、旋转与坐标独立复测 | `NOT_RUN` |

Apple Silicon Mac 是初始宿主样本；Intel Mac 需要扩展样本，不自动宣称支持或排除。第三方 Android 模拟器不以官方 AVD 结果背书；可发现、可控制和完整生命周期是不同能力。iPhone 与 iPad 真机不能只测一种后宣称两种均通过。

Windows、Android、真机与模拟器、iPhone Simulator 与 iPad Simulator 的结果不能互相代替。USB 通过不能推出无线通过，单一版本或样机不能推出整个系列兼容。

## 3. M0：版本、权限与信任前置矩阵

所有版本填写实际完整版本/build，依赖还需 revision/hash。版本组合未测试时保持 `NOT_RUN`，不填写推测的兼容表。

| 检查项 | Android 真机 | 官方 AVD | iOS 真机 | iPhone Simulator | iPad Simulator |
|---|---|---|---|---|---|
| Mac 型号、CPU 架构、macOS 版本/build、GPU、内存、显示器/缩放 | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` |
| Xcode、Command Line Tools、选定开发目录及许可状态；只读记录 | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` |
| SDK/ADB/emulator 或 iOS SDK/Simulator 工具的实际版本与路径脱敏摘要 | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` |
| 目标型号/设备类型、系统版本/build、API/ABI 或 runtime/架构 | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` |
| 路线所需 helper/client/server：来源、版本、commit、hash、许可与再分发条件 | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` |
| 当前用户权限及所选路线实际需要的屏幕录制、辅助功能、自动化等权限 | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` |
| 连接/配对/信任前置与阻塞原因；按下表解释适用性 | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` |

| 目标 | 未来须核对的具体前置；当前均未核对 |
|---|---|
| AND-P | USB 调试及主机授权状态；USB 与无线端点身份关联依据；无线配对和连接分别记录；现有 ADB server、Android Studio 与转发所有权 |
| AND-A | 官方镜像与宿主 ABI/虚拟化条件、已有 AVD 配置与启动状态、实例所有权；不能把 AVD 当成需 iOS 信任或 DDI 的设备 |
| IOS-P | 主机与设备信任、pairing、Developer Mode；按实际版本和路线记录 DDI（Developer Disk Image）需求、来源、兼容/挂载结果或不适用理由；helper 的签名、entitlement、部署及开发者条件 |
| SIM-P | 已安装的 iPhone 设备类型及精确 runtime、宿主/Xcode 匹配、实例所有权；不以真机信任、pairing、Developer Mode 或 DDI 替代 Simulator 检查 |
| SIM-T | 已安装的 iPad 设备类型及精确 runtime、宿主/Xcode 匹配、实例所有权；与 SIM-P 单独记录，不继承其结论 |

DDI 与 Simulator runtime 分别留证，不混作同一依赖。不预设某私有媒体、HID 或 AX 接口可用；其可用性、权限和发行条件均需实测。缺依赖或权限时记录具体原因，不能安装、绕过信任、自动开启 Developer Mode 或重置设备来补齐本轮结果。

M0 未来执行时不通过可能启动 daemon 的设备命令开展“只读预检”，不在预检阶段启动 Xcode 项目、AVD 或 Simulator。

## 4. M1–M3：能力验收矩阵

每一格对应独立记录，至少关联 §8 模板中的一次运行。IOS-P 的每格还需分别关联 iPhone、iPad 真机记录。媒体、输入、感知、安装和生命周期具有独立 readiness，不能合并为“设备已连接”。

| 能力/验收项 | AND-P | AND-A | IOS-P | SIM-P | SIM-T |
|---|---|---|---|---|---|
| 发现、物理设备/端点/会话身份，权限不足与未就绪原因 | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` |
| 授权会话建立、能力探测及各能力 readiness | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` |
| 真实连续画面通路：接收、解码、呈现及时间线 | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` |
| 静态/动画/滚动/旋转/前后台、输入中的画面连续与跟手体验 | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` |
| 鼠标触控、手势、键盘、焦点、坐标映射及输入回读 | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` |
| 中文/英文、IME 组合文本、特殊字符与明确限制 | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` |
| 拒绝旧快照坐标/元素引用、失效会话/控制 lease；人工接管撤销 Agent 写权限并清空未执行动作 | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` |
| 原生可访问性树：真实来源、覆盖与权限；空树/拒绝/不支持分别报告 | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` |
| OCR 独立降级：来源、时间、设备、快照代次、旋转/缩放与过期拒绝 | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` |
| 设备信息、应用列表、安装、启动、结束及失败原因 | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` |
| 截图、基础视频录制、断连与磁盘满时产物收尾；不默认承诺音频 | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` |
| 日志与可取得的崩溃线索；“尚未采集”不能写成“无崩溃” | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` |
| 断连重连、旋转、锁屏/解锁、应用与媒体前后台恢复，记录适用限制 | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` |
| 创建/发现/启动/停止模拟器，已有实例复用及所有权保护；真机以会话生命周期验收 | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` |
| 两小时投屏、连接循环、并行录制/日志/感知、多设备隔离和资源趋势 | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` |
| 显式信任项目后构建→准确产物→明确目标安装→启动；取消及失败恢复 | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` |
| GUI/MCP 共用命令服务：stdio 操作、权限、取消、人工接管与活动证据 | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` |

执行与判定要点：

1. M1 分别验证 Android 真机和官方 AVD；保留 ADB/Android Studio 原始状态与共存证据，不全局 `kill-server`，不清理其他客户端转发，不停止外部拥有的 AVD。
2. M2 分别验证 iPhone、iPad 真机；配对成功只证明配对，不能通过媒体、输入、感知或安装。原生 AX 不可用时单独记录，OCR 通过不能冒充原生可访问性通过。
3. M3 分别验证 iPhone Simulator、iPad Simulator 的设备类型/runtime、生命周期、媒体与输入；平板布局和坐标不能从手机结果推断。停止/删除操作必须核对资源归属；无归属证据不能清理。
4. 输入绑定实际画面方向、显示范围、快照代次和有效控制权。过期动作应拒绝；断连后结果未知的点击、安装等非幂等动作不能自动重放。
5. Android 构建记录 Gradle 模块/variant/flavor、多产物与 split APK 选择及 AAB 边界；iOS 构建记录 Xcode scheme/configuration/destination、签名失败和目标产物。真机与 Simulator 产物不能混用。不信任项目时不执行构建。
6. MCP 首发按 stdio、当前用户隔离及相同设备服务验收；媒体帧不经过 MCP。Codex、Claude Code 互操作结果分别记录。工具 schema/manifest 与 `tools/list` 才是工具覆盖依据，不按参考数量凑数。

## 5. M4：原生主窗口与打包矩阵

先理解直接媒体/输入路线，再验证候选主窗口。外部播放器或 scrcpy 窗口可作为路线实验记录，不能通过主窗口嵌入验收。截图及截图轮询不能证明实时媒体通过。

| 原生呈现/发行验收项 | AND-P | AND-A | IOS-P | SIM-P | SIM-T |
|---|---|---|---|---|---|
| 候选桌面主窗口内真实流、解码/呈现通路及依赖版本 | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` |
| 证据表明媒体帧不逐帧经 React/JSON IPC，不用截图轮询替代 | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` |
| 覆盖层/Inspector、鼠标命中、焦点切换、IME 与原生表面协作 | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` |
| 窗口缩放/最小化/恢复、Retina/显示缩放、跨屏、旋转与坐标 | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` |
| 睡眠唤醒、GPU/表面重建、关闭会话与退出时资源释放 | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` |
| 实际打包后的应用启动、连接、媒体、输入、权限与 helper 工作 | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` |
| 包含组件来源/hash/许可、helper 签名/entitlement、公证与发行限制 | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` |
| 安装/升级/卸载、权限重新评估、依赖缺失与外部工具链共存 | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` | `NOT_RUN` |

开发态通过与打包态通过分别填写，不能以 `dev` 启动替代安装包结果。Mac 站外发行只是待验证路线；未经签名/公证或许可审查的依赖不得被描述为已可发行。当前所有打包和发行能力均未运行。

## 6. 流畅度观察与复现方法

目标是动态画面连续、操作跟手、没有明显可复现卡顿。FPS、帧间隔、延迟、分辨率和码率仅作诊断与回归观察，均不设置固定通过门槛，不以平均 FPS 否定偶发卡顿。

- 每类目标独立记录静态、动态、滚动、输入、旋转、前后台和恢复场景；无线仅对实际支持通道另测，不能从有线外推。
- 同步记录源/接收/解码/呈现阶段能取得的 FPS、帧间隔、长帧、丢帧/重复帧、队列、码率/分辨率、硬解/软解、CPU/GPU/内存趋势。无法取得的指标写“未测得”及原因，不能填零或猜测。
- 静态画面不将重复帧当作新帧；记录卡顿起止、场景、用户可见症状与对应阶段。每次比较只改变一个变量并记录变化。
- 记录输入动作和可见响应、采样方法和时钟边界；不同步的设备/宿主时钟不能直接相减。无法可靠测量端到端延迟时写“未测得”，保留同步宿主标记和体验复现。
- 连续投屏不能出现随时间恶化的延迟或资源增长。旋转、重连等过渡单独记录，后台恢复后复测正常体验。
- 两小时投屏、并行负载、Wi-Fi、温控/省电、低端设备及多设备分别记录结果和适用范围；不能从单一样本泛化。

## 7. 错误恢复与所有权清单

以下都是未来待执行用例；当前状态统一为 `NOT_RUN`。

| 用例 | 预期观察与恢复边界 | 当前结果 |
|---|---|---|
| 无 Mac/目标硬件、SDK、Xcode、镜像/runtime 或 helper 缺失 | 指出具体缺口及受影响能力；无直接证据保持未执行，不用 Windows/mock 替代 | `NOT_RUN` |
| 信任/pairing/Developer Mode/DDI/权限阻塞 | 报告实际原因和用户可执行恢复；不绕过、不重置、不静默改变设置 | `NOT_RUN` |
| ADB、转发、AVD、Simulator 或 helper 所有权不明 | 保留已有资源，不强制停止/重启；阻塞受影响清理或生命周期操作 | `NOT_RUN` |
| 黑屏、卡顿、表面失效、队列持续增长 | 分段留证、单变量复测；可复现问题未解决前不判该能力通过 | `NOT_RUN` |
| 旋转/缩放后旧坐标、过期元素、失效 lease、卡键/焦点丢失 | 拒绝旧动作，撤销控制并按所有权释放输入；恢复后建立新快照/控制权 | `NOT_RUN` |
| 断连、任务取消、人工接管与结果未知 | 分别记录 RPC 与应用任务取消、清空待执行输入；非幂等未知结果不自动重试 | `NOT_RUN` |
| 原生 AX 无数据、权限拒绝或不支持 | 分别显示原因；若使用 OCR，独立标记来源、限制和新鲜度 | `NOT_RUN` |
| 安装签名失败、错目标产物、构建失败/取消 | 保留诊断与产物身份；不混用 Simulator/真机产物，只清理本产品任务 | `NOT_RUN` |
| 录制断连/磁盘满、日志采集中断 | 尽量完成自有产物收尾；报告完整性与缺口，不误报成功 | `NOT_RUN` |
| 睡眠唤醒、退出、升级/卸载 | 回收自有任务/媒体/辅助进程，保护用户 SDK、共享服务与外部实例 | `NOT_RUN` |
| 私有接口或依赖来源/许可不明，开发态可用但打包失败 | 分开记录技术可用与发行可用；不以开发态结果放行发行 | `NOT_RUN` |

## 8. 单次运行证据模板

未来每个“目标 × 能力 × 版本组合 × 通道 × 开发/打包态”复制一份模板填写；当前不创建运行目录或虚构报告。证据建议未来存于 `evidence/local/macos-device/<run-id>/`，存储前核对本地隐私和 Git 忽略策略。

```yaml
run_id: 未执行
executed_at_timezone: 未执行
operator: 未采集
status: NOT_RUN
not_run_reason: 当前无 Mac，无直接实测证据
baseline_plan: 2026-11-19-macos-device-gate
case_id_capability: 未执行
target:
  category: 未采集（AND-P / AND-A / IOS-P / SIM-P / SIM-T）
  physical_subtype: 未采集（IOS-P 分别填写 iPhone 或 iPad）
  local_pseudonym: 未采集
  model_device_type: 未采集
  os_build_api_abi: 未采集
  runtime_version_build: 未采集
  connection_orientation_resolution: 未采集
host:
  mac_model_arch_macos_build_gpu_memory: 未采集
  displays_scaling_power_thermal: 未采集
toolchain:
  xcode_clt_developer_directory_license: 未采集
  android_sdk_adb_emulator_or_ios_sdk: 未采集
  components_source_version_commit_hash_license: 未采集
prerequisites:
  permissions_trust_pairing_developer_mode: 未采集
  ddi_requirement_source_compatibility_mount: 未采集
  runtime_presence_compatibility: 未采集
  helper_signing_entitlements_deployment: 未采集
ownership:
  prior_adb_studio_forwards_avd_simulator_state: 未采集
  resources_owned_by_product: 未采集
  coexistence_cleanup_observation: 未执行
route:
  media_input_perception_install_independent_readiness: 未执行
  exact_backend_decode_surface_and_fallback: 未采集
  dev_or_packaged_artifact_identity_hash: 未采集
  main_window_evidence_no_frame_json_or_screenshot_polling: 未执行
scenario:
  preconditions_reproduction_steps_expected_behavior: 未执行
  actual_symptom_stall_timeline_parallel_load: 未执行
  source_receive_decode_present_metrics: 未测得（尚未执行）
  input_response_method_clock_limits: 未测得（尚未执行）
  queues_drops_repeats_long_frames_resources: 未测得（尚未执行）
  recovery_cancel_takeover_cleanup: 未执行
  one_variable_comparison_and_limits: 未执行
evidence:
  sanitized_logs_trace_recording_build_package_refs: 未生成
  capture_source_timestamp_device_snapshot_generation: 未采集
  signing_notarization_dependency_distribution_refs: 未生成
finding:
  capability_result_reason: NOT_RUN
  prerequisite_blocker_and_next_action: 尚未开始，后续需真实 Mac 和相应目标
  tested_scope_and_unverified_limits: 全部未验证
  reviewer_evidence_refs: 未执行
```

证据中的设备标识、pairing 资料、签名凭证、本机路径、屏幕内容和输入文本不应默认公开或上传。以本地化名关联目标；诊断导出可预览并脱敏。截图可辅助记录界面，但不能单独证明连续流、输入响应或原生主窗媒体路线。

## 9. M5：汇总与决策条件

| 汇总项 | 当前状态 | 缺少的直接证据 |
|---|---|---|
| M0 主机与前置 | `NOT_RUN` | 真实 Mac 版本、权限、依赖与样本 |
| M1 Android 真机 / 官方 AVD | `NOT_RUN` | 两类目标各自能力、共存与恢复记录 |
| M2 iOS 真机 | `NOT_RUN` | iPhone、iPad 各自信任/DDI、媒体、输入、感知与部署记录 |
| M3 iOS Simulator | `NOT_RUN` | iPhone、iPad 各自 runtime、生命周期与能力记录 |
| M4 主窗口与安装包 | `NOT_RUN` | 五类目标原生呈现、打包运行、签名/公证和许可记录 |
| M5 架构决策 | `NOT_RUN` | 完整证据审阅后才能形成 ADR |

未来 ADR 才可对已测试候选作 `PROCEED`、`REVISE` 或 `NO-GO` 决策，必须关联宿主/目标版本、依赖 revision/hash、能力限制、权限、发行约束、卡顿复现及替代路线。部分能力通过不能推出整个平台或整个 Gate 通过。

五类目标及 iPhone/iPad 真机子样本都必须有适用能力的直接证据；完整产品的构建/MCP/长时运行与发行闭环仍需相应证据，不能由可行性实验代签。必需路线失败时调整架构并复核，不静默删减 macOS Android、iOS 真机或模拟器范围。当前不作通过结论或架构决策。
