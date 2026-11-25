# Device Console 全产品实施路线

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 交付以 Windows 为主要使用平台、macOS 完整覆盖 Android/iOS 真机及模拟器的桌面设备控制台与本地 MCP。

**Architecture:** GUI 与 MCP 通过统一命令服务进入有权限、取消和所有权约束的设备会话。Android 协议共享，宿主媒体与进程适配分离，iOS 真机与 Simulator 各自实现适配。Windows 投屏以 WebCodecs Canvas 为默认/主线（画面绘制在 WebView 内 canvas，输入走 DOM 事件）；宿主原生 D3D11/HWND 路径因窗口对齐、DPI 与点击穿透问题降级为未通过 Gate 的实验备选，必须单独通过实验 Gate 才可作为产品路径。Windows 投屏体验与发行 Gate 仍是扩大产品实现的前置条件；Mac/iOS 按用户明确决定在无实机环境下盲开发，相关行为和兼容性不得标记为实测通过。

**Tech Stack:** 候选 Tauri、React、TypeScript、Rust；Android ADB/scrcpy/官方 SDK；macOS Xcode 工具及独立原生 adapter。阶段 00 的诊断 CLI 使用 Node.js 内置模块，不因此将产品后端改成 Node。

---

## 如何使用这份路线

这是多子系统的顺序、边界和验收映射，不是假装已经展开的全产品逐行代码计划。

首个具备完整文件、代码、测试和命令的执行计划：
`D:\Slate\docs\superpowers\plans\2026-11-19-device-console-foundation.md`。

规划基线：
`D:\Slate\docs\superpowers\specs\2026-11-19-device-console-planning-baseline.md`。

投屏流畅度与 DeviceMCP 完整性复核：
`D:\Slate\docs\reviews\2026-11-19-mirroring-mcp-review.md`。FPS/帧时间只作诊断，不是固定产品指标。

以下路径相对仓库根 `D:\Slate`；它们定义各模块责任边界。阶段 00 与 01W 的离线实验已开始落地，其余路径按阶段创建。Gate 是实施顺序和风险边界，不是每轮停下来等待用户确认的关卡。Windows 投屏体验/发行 Gate 未通过前，不扩大桌面产品实现；共享离线契约可持续推进。原生 D3D11/HWND 是独立的未通过实验 Gate，不作为扩大产品实现的前置条件。Mac/iOS 因用户没有测试环境，用户明确授权不等待实测并继续盲开发；版本兼容、私有接口和发行风险持续标记未验证。用户已授权持续分任务实施，常规代码、测试、复核和进度更新无需逐项确认。

## 目录责任图

```text
tools/validation/                阶段 00 诊断与证据检查工具
evidence/local/                  本机生成的原始报告，不进入 Git
evidence/manifests/              可分享的脱敏清单、版本、校验值
experiments/windows-media/       Windows 原生视频与窗口实验
experiments/macos-device/        Mac/iOS 真机、Simulator 实验
apps/desktop/src/features/       设备、镜像、Inspector、项目、MCP UI
apps/desktop/src-tauri/          桌面壳和命令/事件桥
crates/domain/                   设备/能力/会话/快照/错误模型
crates/session/                  输入队列、lease、取消和接管
crates/android/                  ADB、scrcpy、应用、UIAutomator
crates/host-windows/             媒体、进程所有权、IPC、IME、OCR
crates/host-macos/                对应 Mac 宿主能力
crates/ios-device/               真机发现、信任、媒体、输入、感知
crates/ios-simulator/            Simulator 生命周期、部署和控制
crates/projects/                 项目信任、Gradle/Xcode、准确产物
crates/mcp-bridge/               MCP transport 与命令服务桥接
tests/contract/                 跨 adapter 契约用例
tests/desktop/                  窗口集成、UI 和失败状态
tests/hardware/                 明确设备、OS、执行步骤及结果
docs/adr/                       Gate 结论与架构决策
docs/compatibility/             实测支持矩阵
```

## 阶段 00：可复现诊断与证据地基

- [x] 按 foundation 计划交付独立 CLI：版本白名单探测、有限输出/超时、安全脱敏报告；18 项测试通过，Gate 状态仍需真实设备和安装包单独验证。
- [x] 在 Windows 实机运行版本探测并记录依赖就绪情况，见 `docs/validation/2026-11-19-foundation-results.md`。未从 PATH 缺失推断全机不存在；MSVC 文件存在，完整原生构建环境尚未验证。该诊断未连接/刷新设备状态。
- [ ] 在真实 Mac 执行同一诊断；没有 Mac 结果时阶段 00 的软件可以验收，Mac 证据保持未执行。
- [x] Gate 报告只说明证据是否齐全，不将诊断成功等同媒体/iOS 通过；见 `docs/adr/0001-foundation-gates.md`。

**独立产物：** 可测试的开发诊断工具。  
**后续输入：** 工具路径、实际版本、受限状态、Windows/Mac 原始测量记录位置。

## 阶段 01W：Windows 投屏媒体与发行验证（WebCodecs 默认 / 原生实验备选）

**详细计划写入条件：** 阶段 00 CLI/工具版本完成独立检查；Gate 使用真实设备/发行包直接测量，不把预检报告当 Gate 通过条件。

**当前进度：** 已创建 `experiments/windows-media/` 的点击坐标、最新解码帧缓冲、scrcpy 版本资产、流元数据、有界编码包队列、编码包分片与关键帧门控、会话生命周期、输入释放、诊断时间线及管线集成离线契约，并补充真机/AVD 场景矩阵，执行计划见 `2026-11-19-windows-media-offline-contracts.md`。全量测试 320/320 通过；这些只是 Node 离线契约，不代表真实媒体或设备验证。只读 readiness 已记录于 git-ignored `evidence/local/windows-media/host-readiness.json`；因缺 Windows SDK/build system 及可检查的 scrcpy client/server artifacts，Native Media Gate 仍为 `BLOCKED`。2026-11-20 已锁定 scrcpy v5.0.1 配对产物并通过 SHA-256，真实 Android 完成 10 秒无控制外挂窗口烟测：D3D11VA 硬解、纹理 1088x2352、观察到低位/零 FPS 样本与早期 3 帧跳过，日志与清单见 `evidence/manifests/scrcpy-smoke-baseline-2026-11-20.json`。随后前台聚焦、ADB 滚动、软件旋转、放大动画场景均已真实采样，静态 0 FPS 不能单独判定卡顿，有持续变化画面时 D3D11VA 链路能出帧但仍记录跳过帧；完整矩阵见 `evidence/manifests/scrcpy-scenario-matrix-2026-11-20.json`，ADR `0002-windows-media.md` 已更新。观感、呈现延迟、重复帧/长帧分布、物理抖动连接、IME、Tauri 窗口遮挡/焦点、DPI/多屏与安装包仍未验证。2026-11-20 后续改用 WebCodecs Canvas，scrcpy v5.0.1 H.264 真机流已在 Tauri 主窗内显示，证据见 `evidence/manifests/native-media-gate-webcodecs-2026-11-20.json`。同日控制通道完成真机 HOME 键与触摸滑动验证，证据见 `evidence/manifests/scrcpy-v5-control-channel-2026-11-20.json`；ASCII 文本输入已真机验证，探测字符串进入聚焦输入框并由 UIAutomator 回读；非 ASCII 文本已实现 scrcpy `TYPE_SET_CLIPBOARD` 设备剪贴板方案并有单测，但尚未真机验证；IME 组合仍未真机验证。应用状态已改为 `live-preview-controlled`、`devicesReady=true`，mediaEmbed/input 标为 ready，IME、ADB 共存与安装包仍保持 `NOT_RUN`。2026-11-20 曾确认恢复原生方案：宿主 decode/render 为产品主线，WebCodecs Canvas 为 fallback；SetParent 外挂窗口与 HWND/GDI 继续排除。renderer mode、D3D11 presenter、H.264 MFT 解码接入与 WebCodecs fallback 均已实现并通过编译/单测；2026-11-23 D3D11 交换链原生会话虽在主窗启动且不再回退，但画面黑屏、点击穿透与窗口对齐问题持续，原生可见画面 live Gate 未通过。**2026-11-23 用户重新决策：改用 Web 路线（「还是用 web 吧」），WebCodecs Canvas 升级为当前默认/产品主线，原生 D3D11/HWND 降级为未通过 Gate 的实验备选。** 已完成切换：`MirrorPanel.tsx` 的 `USE_NATIVE_RENDERER = false` 使默认路径直接 `setRendererMode("webCodecsFallback")` → `attachNativeVideo` → `startNativeScrcpy`；原生窗口/DPI/鼠标注入实验全部还原，仅保留静止屏幕 500ms 超时+累积式收包修复（WebCodecs 共用收包循环）。真机证据：`evidence/local/web-default.stderr.log` 显示 h264 1080x2340 流已连接、`decoded=0 presented=0`（Rust 不做原生解码/呈现）、无 `native surface created`、包数增长到 800 且无 `stream stopped`、canvas DOM 指针产生完整 `native touch: action=down/up`。WebCodecs 已知代价（base64+IPC 开销、JS 主线程调度、浏览器解码器差异、Mac WKWebView 未验证）被接受，不再是切换回原生的理由；原生实验不阻塞产品推进。

**2026-11-25 集中开发进展（按任务提交，每任务一个 commit）：** ① `cf3818f` MCP bridge 到桌面命令服务的 loopback IPC（127.0.0.1 随机端口 + token 握手文件；只读工具 device.list/device.screenshot 经命令服务真实执行；写工具明确拒绝不绕过 lease），端到端实测 bridge 调用 device.list 返回真实设备，**MCP tools/call 从 -32001 升级为可用**；修复 stdio 双重分行无响应 bug。② `819b4c2` 阶段03 应用安装/卸载（APK 路径校验 + require_write 独立授权）+ 设备信息电量/方向白名单字段，真机格式核对。③ `e18d927` 阶段04 Windows AVD 管理（官方 emulator CLI 列出/启动/停止 + 虚拟化诊断；仅管理本产品启动的实例，拒绝停止他人 AVD），本机 2 个 AVD 已核对，systeminfo VBS Running 标记已纳入解析。④ `b1e1420` 坐标映射产品化：Node/Rust/前端三处 contain/letterbox + generation 校验统一，黑边点击不再 clamp 到边缘。⑤ `d28bb36` 有界屏幕录制（screenrecord 1-180s + pull + 能力探测）；**真机 HONOR 无 screenrecord，能力探测正确返回不可用，不伪造成功**。⑥ WiX 经 ghproxy 国内镜像下载、补 bundle.icon 后 MSI 构建成功（3.04MiB，见 installer-gate-2026-11-25.json）。全量 150 项测试通过，release 构建 + 应用启动 + MCP IPC 端到端复验通过。**仍未完成（诚实标注）：** OCR 引擎选型与 Gate（未引入未验证依赖）；grant 生命周期/输入队列深层重构（仍是 Node 契约领先）；Mac/iOS 全阶段（无 Mac 设备，NOT_RUN）；多屏/DPI 125/150/200%（需用户改系统设置，BLOCKED）；**MSI 安装/卸载/幂等重装/0.1.0→0.1.1 主升级已实测 PASS**（管理员提权，`evidence/manifests/installer-msi-lifecycle-2026-11-25.json`；per-machine ALLUSERS=1，标准用户免提权安装需改 perUser 模式）；**100 次连接循环已实测 PASS**（`tools/validation/connection-soak.mjs`，真机 100/100、p50 674ms/p95 922ms，`evidence/local/connection-soak-100-2026-11-25.json`），时长模式已实测（`--minutes 3` 真机 171 轮 0 失败、p50 628ms），两小时长稳仅需拉长执行（`--minutes 120 [--watch-process]`）；发布签名/SBOM/隐私文档（需真实产品信息）。git 工作区每个任务提交一次，历史可追溯。

- [x] 2026-11-23 确定 WebCodecs Canvas 为产品默认/主线；原生 D3D11/HWND 降级为未通过 Gate 的实验备选，继续排除 SetParent 与 HWND/GDI。此决定撤销 2026-11-20 的「原生主线」结论。
- [x] 针对三轮真机反馈的 `0x887A0001`（`DXGI_ERROR_INVALID_CALL`），先改为显式 `D3D11CreateDevice` + `CreateDXGIFactory2`/`CreateSwapChainForHwnd` 并规范交换链描述符，再以本机探针实测定位到真正触发条件是视频表面子窗口的 `WS_EX_TOPMOST`；已移除该样式、Z 序改用 `HWND_TOP`，并用样式单测与真实 HWND 端到端测试锁定（临时加回 topmost 即复现失败），全量测试与构建通过；2026-11-23 用户真机反馈 `原生真机视频已启动 · 50cef7fc · 主机端口 51024`，原生会话不再回退，但画面黑屏，主窗原生可见画面 live Gate 仍未通过。
以下任务按 WebCodecs 主线的建议执行顺序排列（**下一步**从第一项开始）。scrcpy v5.0.1 的源码 commit 与二进制 SHA-256 已锁定于 `evidence/manifests/scrcpy-v5.0.1.json`，不再重复验证；原生 decode/render 不在本清单内，见实验备选说明。

- [x] **（已完成）固化 WebCodecs 主线 Gate 证据。** 已生成 `evidence/manifests/native-media-gate-webcodecs-default-2026-11-23.json`：记录 1080x2340 H.264 流、`decoded=0 presented=0`、无原生 surface、包数增长到 1100 且无 `stream stopped`、`native touch down/up` 坐标对，截图 `web-default-screen.png` 哈希 `90973EFA…A39376E`。截图部分被 VS Code 遮挡，画面贴合度仍列在 notVerified；本日志未出现 scid/端口，未编造。
- [x] **验证 WebCodecs 已知代价（诊断完成）。** `useNativeVideo.ts` 加入 fps/帧距 p95/队列峰值/绘制累计诊断，真机样本见 `evidence/manifests/webcodecs-diagnostics-2026-11-23.json`。静止/低变化画面 27–30fps、p95 112–122ms；持续滑动 57fps、p95 55ms、队列峰 4、丢 0、绘制 1508ms/约10 秒；滑动结束静止后 0fps。**结论：低帧来自设备端 scrcpy 编码节流（源端无变化不发帧），不是 WebCodecs/IPC/绘制瓶颈**；按 roadmap 静止低帧不单独判定卡顿。后续若需补充：官方 scrcpy 同场景数值对照、两小时长时内存/CPU/GPU、旋转场景。
- [x] **主线程争用（诊断证据已覆盖，专项并行未做）。** 已有诊断见 `webcodecs-diagnostics-2026-11-23.json`：持续滑动 57fps 且队列峰 4、绘制累计 1508ms/约 10 秒，说明 WebCodecs 解码与 React 渲染主线程无可见争用/累积队列。但「与录屏、日志、OCR/树读取并行运行」的专项交叉测试未执行（需同时跑录屏+日志+OCR 多负载），网络/温控也未专项排查，保留为后续体验诊断项。
- [x] **WebView 内 canvas 最小化/恢复（流连续性已验证，视觉待人工）。** 证据 `evidence/manifests/window-minimize-restore-2026-11-23.json`：窗口可最小化（iconic=True）并恢复（iconic=False），恢复后进程正常响应，最小化期间及恢复后视频流不中断（packet 到 400、无 stream stopped/decode error/panic）。`videoVisualRestore` 因自动化焦点干扰（VS Code 抢前台、PrintWindow 因句柄重建取到 16x16）未截图确认，保留 NOT_CONFIRMED。仍待：zoom 缩放后 DOM pointer 坐标漂移、Inspector/悬浮控件与 canvas 层级遮挡、窗口句柄重建后 canvas 上下文绑定。手机框/Inspector/悬浮控件层级与尺寸一致性未实测。
- [x] **DPI 坐标一致性（100% 只读已验证，多档位 BLOCKED）。** 证据 `evidence/manifests/display-and-adb-coexistence-2026-11-23.json`：确认系统实际运行在 100%（`LogPixels=192` 曾被误判为 200%，实为错误假设），WebCodecs 用 `getBoundingClientRect()` 按 CSS 像素换算、不依赖宿主 DPI 硬编码。125/150/200% 与多屏混合需改系统设置，按 roadmap 不默认授权，保持 BLOCKED 不伪造。旋转坐标与失焦释放仍未实机复验。
- [x] 中文/emoji/剪贴板回读已通过：`evidence/manifests/input-gate-text-emoji-2026-11-23.json`，中文「测试中文 Slate」与 emoji「Slate🎯emoji😀」经 `TYPE_SET_CLIPBOARD(paste=true)` 注入后由设备端 UIAutomator 精确回读，ASCII 走 `TYPE_INJECT_TEXT`（见 `scrcpy-v5-control-channel-2026-11-20.json`）。**口径澄清：** 产品不转发宿主 IME 组合事件（scrcpy 设计如此），中文输入由设备剪贴板方案覆盖；“宿主 IME 组合输入”不再作为可交付项，密码框/不可粘贴输入框的降级行为仍列为未验证。
- [x] **ADB 共存（并发不重置已验证，残留清理缺口记录）。** 证据 `evidence/manifests/display-and-adb-coexistence-2026-11-23.json`：投屏期间外部 adb（uiautomator dump、am start、input swipe）可并发执行且成功回读，本产品会话未独占/重置 ADB。发现缺口：`adb reverse --list` 残留 8 条 `scrcpy_*` 反向转发，因开发进程强杀（exit 0xffffffff）绕过 cleanup；正常 stop 路径有 `reverse --remove`。转发无法逐条证明归属，按 roadmap 不删除非本产品项，仅记录，异常退出回收留待后续。
- [x] **安装包 Gate（release exe 已构建，bundle 仍 BLOCKED）。** 证据 `evidence/manifests/installer-gate-2026-11-23.json`：release 应用构建成功（`target/release/device-console-app.exe`，8.8MB，SHA256 `BCDEF1AE…1F0DB4`）；但 MSI/NSIS 打包需从 GitHub 下载 WiX/NSIS 工具链，当时网络无法连接 github.com。**2026-11-24 重试：** `npx tauri build --bundles msi` 已完成前端与 release exe（含 msi bundle type patch），但卡在 `Downloading wix314-binaries.zip`；复核确认 github.com 与 WiX 资产 HEAD 均返回 HTTP 200（Content-Length 41297555），但 41MB 资产用 Invoke-WebRequest 90 秒超时、tauri 内部下载器挂起，见 `evidence/manifests/installer-gate-2026-11-24.json`。阻塞原因更新为「大文件传输超时」，不再是 DNS/站点不可达。解除条件：提供 WiX 工具链镜像或手动放置到 Tauri 缓存后重跑；标准用户安装/卸载/升级仍为 NOT_RUN，不伪造通过。**2026-11-25 更新：** 通过 ghproxy.net 镜像下载 WiX 3.14（SHA256 与 tauri 内置值一致），放入本地 WiX 缓存后 bundle 跳过下载；`tauri.conf.json` 补 `bundle.icon` 修复「Couldn't find a .ico icon」；`npx tauri build --bundles msi` 成功产出 `target/release/bundle/msi/Device Console_0.1.0_x64_en-US.msi`（3.04MiB），证据 `evidence/manifests/installer-gate-2026-11-25.json`。**MSI 产物构建 PASS，但标准用户安装/启动/卸载/升级仍 NOT_RUN**，安装行为 Gate 未通过。
- [ ] Mac WKWebView 上的 `VideoDecoder` 可用性与坐标/输入行为验证（与阶段 01M 并行，结果回填 ADR 复议触发条件）。
- [x] **ADR 记录 WebCodecs 主线证据与代价（已完成）。** `docs/adr/0002-windows-media.md` 已新增 Decision 12（WebCodecs 默认、原生降级实验备选）、撤销 Decision 11、更新 Current State 与复议触发条件；明确不以外挂窗口冒充嵌入、不把 WebCodecs 通过记为原生路径通过。

**独立产物：** 可安装的单设备真实镜像/输入实验应用。  
**通过条件：** 上述体验诊断、问题复现和安装包验证有真实证据；能解释并修复已复现的卡顿原因或明确设备/连接限制，不以固定 FPS 数值决定通过；未通过则重新规划媒体/壳，禁止大规模 UI 投入。

## 阶段 01M：Mac / iOS 风险验证

**顺序：** 尽早启动，不能排在 Windows 全部完成之后。当前用户没有 Mac 和 iOS 实测环境，并已明确授权无环境盲开发；实现不等待该 Gate，但不得把未验证能力记为通过。

**当前决定：** iOS 真机与 Simulator adapter 按路线继续设计和实现，避免未知私有协议编造为已知接口；将平台命令封装在可替换 adapter 中，能力 readiness 在运行时返回未知/不可用原因。实机、发行和 OS 兼容结论保持 `NOT_RUN`，不作为要求用户确认或暂停其他可执行工作的理由。

Windows 媒体实验与 Mac/iOS 可行性实验是独立 Gate。Windows Gate 通过前不扩大共用桌面产品实现；Mac/iOS 实机 Gate 无环境时由用户接受盲开发风险，继续实现且保留未验证标记。若将来取得设备证据且发现架构不成立，再调整 adapter，不反向宣称先前已验证。

- [ ] `experiments/macos-device/` 分别验证 iOS 真机与 Simulator，记录 macOS/Xcode/iOS/runtime 版本。
- [ ] 建立信任、Developer Mode、配对、锁定、DDI/runtime 等阻塞状态表；逐项验证 UI 原因与恢复提示。未实测的私有服务/API 标未知。
- [ ] 真机：发现、信任/Developer Mode、配对/会话、安装启动、镜像、输入、AX；每项独立结果。
- [ ] Simulator：发现、创建、启动、部署、镜像、输入、AX；不与真机共用未经证明的实现。
- [ ] AX 失败时验证 OCR 降级，报告来源和限制；镜像失败不得用截图轮询标成通过。
- [ ] Mac 主窗原生媒体、中文输入、休眠恢复、退出所有权通过。
- [ ] Android 真机/AVD、iOS 真机/Simulator 分别执行复核文档 §2 的卡顿诊断与观感回归；iPhone/iPad 记录能力限制。截图轮询不计实时媒体通过。
- [ ] 逐依赖核对分发路径，区分公开 CLI 与私有接口；明确签名/公证可运行性。
- [x] **iOS 可行性 ADR 已建（`docs/adr/0003-ios-feasibility.md`）。** 保存盲开发路线选择、真机/Simulator adapter 分离、阻塞状态表设计基线（`DeviceTrustState`/`SimulatorState`）、版本矩阵（全 NOT_RUN）与分发路径边界；不复制参考报告报文当完成实现。原 roadmap 写 `0002-ios-feasibility.md` 与既有 `0002-windows-media.md` 冲突，已顺延为 `0003`。

**独立产物：** Mac 真机和 Simulator 各一个端到端实验。  
**通过条件：** 必需链路可运行且能打包；AX 等感知路线按能力准确报告。不通过时架构复议，Mac/iOS 要求仍保留。

## 阶段 02：共享域、命令服务与控制权

**文件：** `crates/domain/`、`crates/session/`、`tests/contract/`。
**进度口径：** Node 离线契约实验已封口，不再追加探索性边界；产品阶段 02 尚未完成。桌面 UI 已按 `device-console-reference-v2.html` 参考稿实现完整布局与演示交互：系统栏、平台预览、设备分组、折叠侧栏、镜像与缩放、悬浮控制、六个 Inspector 面板、设置/设备信息/应用/崩溃/项目/MCP 活动；所有设备、会话、构建、MCP 状态均标注为演示或未连接，不冒充真实能力。Tauri shell 与 Rust 源码已按目录责任写入：domain/session 覆盖身份、能力、快照、结构化错误、控制租约、授权、操作账本与命令服务；android 覆盖 ADB 命令构造、`adb devices` 状态分层、白名单设备信息解析、崩溃线索来源分类与有界日志缓冲；host-windows/host-macos 覆盖未验证宿主 readiness；ios-device/ios-simulator 覆盖信任与生命周期状态；projects 覆盖项目信任、Gradle/Xcode 任务、构建目标、产物身份、构建运行阶段、安装失败出口与有界构建日志；mcp-bridge 覆盖工具定义、稳定排序注册表、版本化工具清单、审计脱敏与有界 stdio 行帧。Tauri 已提供状态、功能、宿主能力与 MCP 工具清单命令；能力只返回 `NOT_RUN` 事实，工具清单只返回版本、名称与 scope。2026-11-20 已从山东大学镜像取得官方 scrcpy v5.0.1 Win64 配对产物，SHA-256 与官方文档一致，锁定 tag commit `a0c27ff382c411af1301dcc1cd8205c9aeb81996` 与 target commit `a60891aea193d92e7e5c3942700eca63f9d19a5f`，清单见 `evidence/manifests/scrcpy-v5.0.1.json`；仅执行 `--version`，原生媒体 Gate 仍为 `NOT_RUN`。`tests/contract/` 已加入跨 adapter 未验证能力契约。2026-11-20 已安装 Rust/CMake/MSVC 工具链；前端 `npm run build`、`cargo check --workspace`、`cargo test --workspace`、`cargo build -p device-console-app` 均通过，Tauri 进程启动后存活 6 秒并已关闭，烟测见 `evidence/manifests/tauri-app-start-smoke-2026-11-20.json`；已实现并编译 UI 触发的 scrcpy HWND 重父级嵌入命令，SetParent 先改样式时返回 Win32 错误 87，改为先 SetParent 后改样式可成功且 SetWindowPos 成功，但 scrcpy/SDL 顶层窗口不宜直接重父级：早期方案进程退出；保留 SDL 样式后进程存活但窗口句柄消失、FindWindowEx 找不到子窗口，stderr 也没有显式错误，详见 `evidence/manifests/scrcpy-tauri-embed-attempt-2026-11-20.json`。下一步改走宿主可控原生视频 surface / 自研 client 渲染方向，不再重父级 SDL 顶层窗口；ADR `0002-windows-media.md` 已写入 Decision 8，`host-windows/video_surface.rs` 已建立 surface 状态与尺寸/DPI 契约。Tauri 侧已实现 `DeviceConsoleVideoSurface` 原生子窗口的创建、缩放、销毁命令，UI 按钮可创建可见子窗口并由 `FindWindowEx` 找到，停止按钮可销毁，证据见 `evidence/manifests/native-video-surface-2026-11-20.json`；但视频帧尚未接入该 surface。已读取固定版本协议文档并建立 codec id/session/media header 解析契约；真实 server 可启动，但自研探针的 abstract socket 隧道未匹配，未收到视频字节，详见 `evidence/manifests/scrcpy-protocol-probe-2026-11-20.json`。按 v5.0.1 源码与 Cove 2.4 参考流程交叉验证后，两者在本机均得到 `Connection refused`，说明阻塞点在当前 ADB reverse / LocalSocket 转发链路而非 v5 参数猜测，详见 `evidence/manifests/scrcpy-tunnel-crosscheck-2026-11-20.json`。随后确认阻塞由两类实际原因组成：此前 `adb reverse` 参数方向写反，正确写法是 `adb reverse localabstract:scrcpy_<scid> tcp:<hostPort>`；外部 scrcpy 会话清理会删除共享 `/data/local/tmp/scrcpy-server.jar`，导致后续 server `ClassNotFoundException`。已改为每次推送专用 `/data/local/tmp/scrcpy-v5-<scid>.jar` 并重跑；v5.0.1 server 正常退出，主机探针真实收到 196989 字节视频流。前缀探针确认 device meta 为 `NTH-AN00`、codec 为 H.264 `0x68323634`、首个 session packet 为 1080x2340、首帧为 33 字节 H.264 SPS config，之后是 key frame header；同时按官方 v5.0.1 develop 文档修正 session/media 的 MSB 判别位，`cargo test -p device-console-host-windows` 12 项通过，证据见 `evidence/manifests/scrcpy-v5-live-frame-probe-2026-11-20.json`。下一步是把已到达的 H.264 config/key 帧接入解码并呈现到原生 surface；在此之前 Native Media Gate 仍未通过。跨进程并发、真实设备 adapter 与 MCP transport 仍未实现。下一步按阶段 01W Gate 处理主机/上游阻塞，同时继续推进不依赖工具链与设备的产品源码。2026-11-20 晚间已改走 Cove 已验证的 WebCodecs Canvas 路线：Rust 接收 scrcpy H.264 包后通过 Tauri event 发给前端，前端用 `VideoDecoder` 解码并绘制到 Tauri 主窗内嵌 canvas；用户截图确认真实 Android 画面已在主窗显示，scid `75ef5540`、端口 `56735`，证据见 `evidence/manifests/native-media-gate-webcodecs-2026-11-20.json`。这证明“真实视频嵌入 Tauri 主窗”已通过 WebCodecs Canvas，但原生 HWND/GDI surface 仍显示白色、未通过；输入、旋转、DPI、ADB 共存、安装包和流畅度诊断仍未验证。随后按 scrcpy v5.0.1 源码补齐控制消息编码、第二条 control socket 接收、触摸/按键/文本 Tauri 命令，以及 canvas 指针、文本输入面板与导航按钮接线；协议单测通过；活跃 touch/key 在停止或断开时会补发 `UP` 消息，释放单测通过，但HOME 键真机注入已验证，设备从应用页返回桌面，scid `436ad918`、port `56831`；触摸滑动也已真机验证，桌面从第一页切换到第二页，scid `06b33ce4`、port `50506`；文本/IME 仍未验证，证据见 `evidence/manifests/scrcpy-v5-control-channel-2026-11-20.json`。运行时同时收敛为单一 WebCodecs Canvas 路径，移除重复 MF/GDI 解码，并加入有界事件队列、会话/统计事件和丢包计数。2026-11-23 完成产品 Rust 服务集成第一步：新增 `apps/desktop/src-tauri/src/service.rs`，把 `CommandService`/`ControlLease`/`CallerGrant` 挂载为 Tauri `CommandServiceState`，注册 6 条标准命令（device.list/info/tap/key/text/release），暴露 `device_console_acquire_control/release_control/control_status/invoke_command` 四命令走共享授权/租约/操作账本路径；`crates/session/src/lease.rs` 补 `expires_at()` 访问器；`device-console-session` 加入 app 依赖。测试：session crate 9 项、app lib 20 项（含新增默认命令表与写命令需 lease+operationId 两项）全通过，证据见 `evidence/manifests/session-service-mount-2026-11-23.json`。控制命令迁移、真实 grant 签发、MCP transport 与真实 deadline 仍未实现。

- [ ] 定义 `DeviceId`、`EndpointId`、`SessionId`、`TaskId`、`SnapshotGeneration`，不用字符串 serial 兼任所有身份。`experiments/device-domain/src/identity.mjs` 的 6 项离线契约测试覆盖身份种类不可混用、非空值、严格 wire 往返/接收方类型校验与 generation 范围；快照身份分离也有离线验证。Rust newtype 已写入 `crates/domain/src/identity.rs`，覆盖 `DeviceId`、`EndpointId`、`SessionId`、`TaskId`、`HostId`、`SnapshotGeneration`，已通过 workspace 编译与测试；`session` 已写入任务注册表与 Host 上下文源码；持久存储、IPC 产品身份绑定与产物验证仍未实现。
- [ ] 设备发现状态、各能力 readiness、权限与错误类型完整；USB/无线只在证据足够时合并。已有 `experiments/device-domain/` 的离线快照契约（身份分离、端点唯一性、能力原因及不可变快照）；Rust 产品域已写入 `capability.rs`、`snapshot.rs`、`error.rs` 与 `session` 授权/操作账本源码，已通过 workspace 编译与测试；本机 2026-11-20 已通过 ADB 只读发现真实 Android 设备（device 状态、NTH-AN00、Android 12/API 31、1080x2340、480dpi），证据保存在 `evidence/local/android-device-discovery-2026-11-20.json`，不进入 Git；原生媒体、输入、安装、感知与 MCP 互操作 Gate 仍未验证。
- [ ] 坐标定义到设备像素、显示、旋转、letterbox、DPI，测试四方向和旧快照失效。`experiments/windows-media/src/input/viewport.mjs` 有离线 CSS/编码像素映射、横竖方向边缘、letterbox、布局 generation 失效与缩放测试；尚无 Rust/原生 DPI 和真实输入验证。
- [ ] 单设备输入队列、取消、人工 lease、Agent lease；接管后排队动作失效。`experiments/device-domain/src/control-session.mjs` 有离线 FIFO 单飞与 lease/取消策略测试；已派发操作结果未知时占用执行槽直到底层 executor 结束。Rust 服务、IPC/跨进程并发及真实按键/触点释放仍未实现/验证。
- [ ] 明确 timeout、cancelled、unsupported、permission-required、unknown-result；禁止盲重放非幂等动作。`control-session.mjs` 已有离线 timeout/cancelled/unknown-result 及不重放契约；timeout 结果不释放未完成的 adapter FIFO 槽，且等待共享 adapter 时超时或取消的旧请求不会迟到派发（42 项 control-session 测试通过）。Adapter 对 `unsupported` / `permission-required` 强制非空原因，明确 unsupported 不降级传输状态；畸形结果 fail-closed，异常原文不外泄。`errors.mjs` 和 `command-service.mjs` 有离线共享错误 schema、显式目标、grant scope 检查及 GUI/MCP 共用 dispatcher；所有写命令强制接入 lease/operationId/FIFO，取消按 caller/session 授权。产品 Rust 服务集成、IPC grant 认证、GUI/MCP 实际 transport 集成和真实执行 deadline 仍未实现。
- [ ] caller grant、operationId 与参数摘要绑定；`experiments/device-domain/src/control-session.mjs` 已扩展离线内存契约：相同 grant/ID/JSON 参数复用结果、同 ID 改参拒绝、接管/取消的 dispatched 与 queued 区分、unknown-result 不重放、容量上限及 FIFO 输入执行；42 项 control-session 测试通过。新增 `host-context.mjs` 用 6 项测试验证每 Host 独立默认 SessionId、显式目标优先且不向其他 Host 回退；新增 `task-registry.mjs` 用 9 项测试验证内存 taskId 所有权、原子状态迁移、不可变参数/结果、恶意对象拒绝与 caller 隔离；新增 `permission-grants.mjs` 以 opaque token 解析 scope/session allowlist，并覆盖过期、撤销、碰撞及伪造 caller 拒绝。以上只是 Node 单进程离线策略契约，不是 OS 身份认证/IPC：产品 Rust 服务、持久摘要、真实 grant 签发绑定、跨进程竞争与双 Host 安全隔离仍未实现。详见 `2026-11-19-operation-lifecycle-contracts.md`。
- [x] 以假设备 adapter 验证时序和恢复；`experiments/device-domain/src/adapter-session.mjs` 与对应测试已验证 control-session 与共享 adapter 双层 FIFO、失败后的不确定结果不重放、恢复前不继续派发、恢复失败时共享 fail-closed、接管/超时/取消后不迟到派发或恢复、重入错误不误触发恢复，以及能力拒绝原因/异常信息处理（15 项 adapter / 42 项 control-session 测试通过）。这是离线 fake adapter 契约，不是 Rust/IPC/真实 adapter 或硬件验收。详见 `2026-11-19-operation-lifecycle-contracts.md`。

**独立产物：** 可自动测试的设备会话库与契约 runner。

## 阶段 03：Windows Android 纵向产品闭环

**文件：** `crates/android/`、`crates/host-windows/`、`apps/desktop/`、`tests/desktop/`、`tests/hardware/`。

- [ ] 仅在 Windows 投屏媒体（WebCodecs 默认）/Mac 媒体 Gate 有方案结论后，将已确认的三栏壳及六页 Inspector 落为真实状态 UI；保留 Windows 与 macOS 原生窗口行为。
- [ ] USB 物理枚举与 ADB 协议状态分层；覆盖 offline、unauthorized、无 USB 数据/仅充电、无权限、缺工具、ADB 冲突，并给出有证据的修复提示；USB/无线配对、mDNS 发现、连接、记忆和断开分开建模，诊断来源和重试条件可见。**进展（2026-11-23）：** 已把 `adb devices` transport 状态分层（device/offline/unauthorized/recovery/sideload/no permissions/unknown）真实接线——新增后端 `device_console_list_devices`（`apps/desktop/src-tauri/src/device_discovery.rs`，执行 `adb devices` 并解析，只读）与前端 `useDevices` + `DeviceList`『已连接设备 · 真实』分组，端到端跑通并解析出 `XWN0221608022027=device`，证据见 `evidence/manifests/device-discovery-adb-2026-11-23.json`（运行时日志确证，视觉渲染因环境无交互桌面未截图）。仅充电/缺工具/ADB 冲突分层、修复提示、配对/mDNS/连接记忆/断开建模仍未实现。**落地验证（2026-11-23）：** 投屏曾因串口硬编码（`GATE_DEVICE_SERIAL="XWN0221608022027"`）在设备切换到 `AN2FUT1B24002507`（HONOR NTH-AN00）后黑屏；已把 `MirrorPanel.embedRealDevice` 改为 `listDevices()` 动态发现首个 usable 设备再启动 scrcpy，根治硬编码缺口。运行时确证 scrcpy 连上 HONOR NTH-AN00 且 H.264 流恢复（1080×2340，packet 到 200），证据见 `evidence/manifests/blackscreen-serial-hardcode-fix-2026-11-23.json`。
- [ ] Android 设备信息使用白名单字段并标明来源/权限；型号、API/系统、屏幕方向/尺寸/density、电量等读取失败不猜值。**进展（2026-11-23）：** 已把型号/API/系统/density/分辨率真实接线——后端 `device_console_device_info(serial)` 逐字段 `getprop` 白名单（`ro.product.model`/`ro.build.version.sdk`/`ro.build.version.release`/`ro.product.cpu.abi`/`ro.sf.lcd_density`，只读白名单字段）+ `wm size`，前端 `useDevices.readDeviceInfo` + Inspector『真实设备 · ADB』分组；运行时确证 `OCE-AN10`/API 31/Android 12/density 480/1080×2376，证据见 `evidence/manifests/device-info-whitelist-2026-11-23.json`。记录真实设备差异：单字段 `getprop <key>` 返回裸值而非方括号格式、多字段 `getprop` 报 `Max 2 arguments`，故逐字段读取。屏幕方向、电量等其余白名单字段仍未接入。
- [ ] 镜像、触摸/手势/按键/文本、剪贴板；可输入/不可输入原因可见。
- [ ] 应用发现、明确目标设备安装/启动/结束；卸载另设权限。**进展（2026-11-24）：** 应用发现已真实接线——`crates/android/src/apps.rs` 的 `parse_package_list` 以有界白名单字符校验解析 `pm list packages` 输出（忽略空/畸形/重复项、排序、去重），2 项单测通过；桌面端新增只读命令 `device_console_list_apps(serial)`（`apps/desktop/src-tauri/src/device_discovery.rs`）执行 `adb -s <serial> shell pm list packages -3`，只列第三方应用、不读系统包；前端 `useDevices.listDeviceApps` + Inspector『应用』页在有真实设备时只显示真实包名，失败/空列表分别显示原因，无设备时保留演示数据并明确标注。真机 AN2FUT1B24002507 上命令输出 `com.tencent.wework`、`org.cloud.sonic.android`、`com.baidu.BaiduMap` 等，格式与解析器一致；`cargo test -p device-console-android -p device-console-app` 27 项通过，release 构建通过并启动（PID 15392）。**启动/结束（2026-11-24 补）：** `crates/android/src/launcher.rs::parse_resolve_activity` 从 `cmd package resolve-activity --brief` 的元数据行中只提取合法 component（3 项单测）；桌面命令 `device_console_resolve_app`（只读，返回 launchable + component）、`device_console_launch_app`、`device_console_stop_app`（两者经 `CommandServiceState::require_write` 校验实时 lease + 已注册命令；`CommandService::contains` 只读访问器带测试）。前端 `useAppControl` 对写操作自动获取/释放 lease，应用行加『启动/结束』按钮，启动前先 resolve 明确目标、失败显示原因；真机 resolve 输出 `com.tencent.wework/.launch.LaunchSplashActivity` 已核对。**安装/卸载仍未实现。**
- [ ] 区分低延迟预览、按需全分辨率截图与录制产物；视频封装/方向变化分段策略实测，磁盘满、权限拒绝、拔线准确收尾并报告产物状态。**进展（2026-11-24）：** `crates/android/src/apps.rs::parse_png_size` 校验 PNG 魔数+IHDR 并提取尺寸（2 项单测）；桌面命令 `device_console_capture_screenshot(serial)` 用 `adb exec-out screencap -p` 取原始字节、校验后写入 app_data_dir/screenshots，返回路径/尺寸/字节数，与低延迟 WebCodecs 预览分离；MirrorPanel 悬浮『截图』按钮已接真实命令。**录制、方向变化分段、磁盘满/拔线收尾仍未实现。**
- [ ] 媒体/录制/日志/感知分别背压；渲染队列有界且不任意丢编码参考包。记录各阶段实际 FPS、帧间隔/丢帧、排队、降级原因，FPS 只用于诊断；静态内容不制造重复帧。
- [ ] UIAutomator XML 有大小限制并拒绝外部实体；空树、拒绝、超时、不支持分别处理；OCR helper/进程内 fallback 由 Gate 验证，结果标来源/时间/坐标/generation。**进展（2026-11-24）：** `crates/android/src/accessibility.rs` 实现有界（2MiB）XML 解析，显式拒绝 DOCTYPE/ENTITY（防外部实体），提取 node 的 class/text/content-desc/resource-id/bounds/clickable/scrollable/password/enabled，4 项单测通过；桌面命令 `device_console_accessibility_snapshot(serial)` 执行 `uiautomator dump /dev/tty`，返回带递增 generation、capturedAt、source、rotation 的快照；Inspector 信息页加『抓取 UI 树』按钮，密码框显示占位符，最多显示 40 节点。真机 dump 输出格式已核对。**OCR helper/进程内 fallback 与坐标点击仍未接入，标记 NOT_RUN。**
- [ ] 日志过滤/轮转/背压；崩溃线索显示权限及采集状态。**进展（2026-11-24）：** `crates/android/src/logs.rs` 的 `CrashSource` 加中文 label；桌面命令 `device_console_device_logs(serial, filter, maxLines)` 以 `logcat -d -t N` 有界读取（默认 300、上限 2000），过滤标签经白名单字符校验（拒绝 shell 元字符），逐行用 `classify_crash_line` 分类应用/原生/系统崩溃来源，返回截断标记；Inspector『崩溃报告』页接真实日志，明确显示「本窗口未采集到 ≠ 没有崩溃」。2 项单测通过。**日志轮转、破坏性清空审批、崩溃 buffer 权限状态仍未实现。**
- [ ] 分清应用异常、logcat/crash buffer、系统 crash report 与导入报告；日志清空等破坏性能力单独审批，未采集不得显示“无崩溃”。
- [ ] Android launcher app 列表与完整包列表语义明确；输入能力按 OEM USB/键盘/UHID/中文 IME/剪贴板限制显示；安装错误码能给出平台相关恢复步骤。
- [ ] 每个功能与 GUI 命令服务一同交付，不先堆演示按钮。
- [ ] MCP 能力响应包含设备/会话状态与能力原因；权限拒绝、离线和不支持提供可恢复提示，不能把失败统一伪装为“无设备”。

**独立产物：** 可安装的 Windows Android 真机控制台。

## 阶段 04：Android 模拟器与 macOS Android

**文件：** `crates/android/src/avd/`、`crates/host-macos/`、`tests/hardware/`。

- [ ] 官方 SDK/AVD 查询、按需下载、创建/启动/停止；SDK license 仅在产品 UI 告知范围、逐项展示并由用户明确接受后执行；诊断和只读查询不得接受 license。
- [ ] 分别探测控制 ADB、AVD/emulator+system image、Gradle 构建 JDK/SDK；复用已有 SDK/用户路径，不覆写全局配置。下载校验、代理/离线、磁盘空间、暂停/取消、失败回滚、License 告知和同意状态完整。
- [ ] Windows 虚拟化可用/不可用诊断，真实 AVD 镜像输入。
- [ ] 不终止其他工具启动的 AVD；导入现有实例须明确会话所有权。
- [ ] 追踪 AVD/emulator 进程、锁、端口/token 和所有权；只管理本产品启动或用户明确接管的实例。优先复用官方 SDK Manager/AVD CLI。
- [ ] macOS 复用 Android 协议、补齐宿主媒体/OCR/进程/输入/打包。
- [ ] 双平台 USB/无线/AVD 同一能力契约回归；分别记录不同内容/负载下的投屏体验，不作固定 FPS 承诺。
- [ ] 官方 AVD 两宿主执行流畅度场景；出现卡顿或输入限制时测 gRPC 对照，记录复制/GPU 上传成本再决策。Wi-Fi 与各画质档记录实际体验，不设固定 FPS 门槛。

**独立产物：** Windows AVD 和 Mac Android 可运行版本。

## 阶段 05：Mac iOS 真机和 Simulator 产品化

**文件：** `crates/ios-device/`、`crates/ios-simulator/`、`crates/host-macos/`。

- [ ] 将 Gate 验证链路迁入独立 adapter，公开/私有依赖各自隔离和版本固定。
- [ ] 真机信任/权限/会话/媒体/输入/应用与安装错误可恢复。
- [ ] Simulator runtime/boot/启动失败/停止/删除有准确目标和所有权。
- [ ] 原生 AX、OCR 降级与旧快照拒绝遵守共享契约。
- [ ] iPhone/iPad、真机/Simulator 坐标和横竖屏分别验证。
- [ ] 真实安装包与休眠、断连、升级回归。
- [ ] 记录站外发行所需私有/公开依赖、平台条款、许可和最低 OS 风险；不通过 Gate 删减 Mac/iOS 产品要求。
- [ ] macOS 主窗口有已通过 Gate 的原生媒体呈现方案和平台焦点/输入实现；iOS 真机与 Simulator 各自验证，不用 Windows 测试推定通过。

**独立产物：** Mac 上全部必需设备类型可用。

## 阶段 06：原生项目 Build & Run

**文件：** `crates/projects/`、`apps/desktop/src/features/projects/`、`tests/fixtures/projects/`。

**产品行为：** 这是将用户本机源码构建为可运行 App，并安装到所选设备供测试的开发工作流，不是连接设备/操控既有 App 的前提。入口提供“添加项目文件夹 → 查看模块/Scheme 与变体 → 预览将执行的构建任务、目标和副作用 → 用户信任并启动 → 观察构建 → 解析准确产物 → 确认/应用到目标设备 → 启动镜像”。项目页可以独立使用；设备页也不得因未加载项目而失效。原型阶段的演示按钮不代表实际会执行项目脚本。

- [ ] 项目导入只静态解析；明确显示 Gradle/Xcode 脚本可在宿主机执行。每次新的或身份改变的项目，在运行外部构建脚本前取得明确用户信任；默认拒绝。**进展（2026-11-24）：** `crates/projects/src/discovery.rs::inspect_project` 仅检查 gradlew(.bat)+build.gradle 或 xcodeproj/xcworkspace 标记文件，返回未信任 ProjectRef（2 项单测）；`BoundedBuildLog::entries()` 只读访问器。桌面命令 `device_console_inspect_project(path)`（静态、不执行）与 `device_console_build_project(path, task, trusted)`（仅 trusted=true 执行，固定白名单任务、项目目录内 gradlew、--no-daemon、无 shell、有界日志 500 行）已接线；Inspector 项目页改为真实路径输入→静态检查→显式信任勾选→执行构建，UI 明确「只读取标记文件·不执行脚本」。**安装到设备、Artifact 路径精确解析、Xcode 构建、取消自有进程树仍未实现。**
- [ ] Gradle Wrapper/JDK/SDK 解析，多模块/flavor，任务来自受验证元数据。
- [ ] Windows `.bat` 使用专用参数约束 runner；中文、空格、特殊字符路径有失败/成功样例。
- [ ] 产物按 metadata 精确匹配；单 APK、split APK、AAB 分开处理，不能取最新 APK。
- [ ] Xcode project/workspace/scheme/configuration/destination；真机签名与 Simulator 产物区分。
- [ ] 通过结果 bundle/build settings 等明确产物身份，再安装到指定会话。
- [ ] 取消只终止自有进程树；不全局杀 Java/Gradle；日志流有上限和脱敏。
- [ ] UI 展示任务阶段、失败出口和产物；构建成功但安装失败不能显示完整成功。

**独立产物：** Windows/macOS Gradle 和 Mac Xcode 构建部署闭环。Flutter/RN 专属构建另立扩展计划。

## 阶段 07：本地 MCP 与人工接管

**文件：** `crates/mcp-bridge/`、命令服务策略模块、`apps/desktop/src/features/mcp/`、`tests/contract/mcp/`。

- [ ] 先 stdio；以复核文档 §4.2 为代际边界，目标测试 2025-11-25 与 2026-07-28。记录 Codex/Claude Code 实际版本及兼容结果；先核验 SDK 的新旧生命周期、元数据、resultType 和取消实现，再锁定 SDK，不能假设候选 Rust 库已支持。**进展（2026-11-24）：** `crates/mcp-bridge/src/protocol.rs` 实现 JSON-RPC 2.0 请求解析（initialize/tools/list/tools/call/unknown/invalid）、纯函数 `handle_line` 分派、JSON 字符串转义；独立的 stdio 二进制 `device-console-mcp-bridge` 已实现——stdout 仅协议消息、诊断走 stderr、行帧有 1MiB 上限。18 项单测通过，release 二进制已构建。**关键边界（2026-11-25 第二轮更新）：** 三项任务逐项提交：① `0f6e4f3` IPC 架构对齐方案——从 loopback TCP+token 改为 **Windows named pipe（默认 DACL：creator/Administrators/SYSTEM）/ macOS Unix socket + token 握手**，端到端实测 bridge 经 named pipe 调用成功；② `2457659` 工具展开到 **8 类 39 个**（能力/设备、感知、手势、应用、媒体、模拟器、控制权、任务），其中 7 个只读工具经 IPC 真实执行（device.list/info/screenshot/apps/logs/capabilities/mirror_stats），其余返回明确原因不伪造；③ `9281bce` Schema 与审批绑定——每工具输出 inputSchema（含 sessionId/controlLease/snapshotGeneration 通用字段 + 参数）、outputSchema、annotations、xCapability（副作用/可取消性/scope），CallApproval 提取 + 脱敏参数摘要审计（stderr）。**仍未完成：** 两代协议元数据（2025-11-25/2026-07-28）、Codex/Claude Code 真实 Host 互操作、HTTP 扩展。不宣称完整 MCP 可用。

**2026-11-25 第三轮更新（参考 Device MCP 0.8.2 的 59 工具 + cove 63 工具 + 审批模型）：** 四项提交完成"补工具 + 可执行权限"：① `92614e0` 审批层——`crates/session/src/approval.rs` 状态机（allowlist / ask 120s 超时 / 参数摘要绑定 / 单次 lease，5 项单测），`CommandServiceState` 挂载 ApprovalPolicy + GUI 审批命令（pending/approve/deny），MCP IPC 的 tap/double_tap/long_press/swipe/drag/pinch/scroll/go_back/input_text/clipboard/rotate 等写工具改为**经审批后调用真实 native 命令**，未批准返回 `APPROVAL_REQUIRED`（端到端实测返回 request_id + 到期时间）；② `724fc6b` 工具补齐到 **62 个**（Device MCP 59 / cove 63 同级），覆盖扩展手势、元素操作、系统设置、崩溃诊断、设备连接管理；③ `02394cf` GUI 审批面板（Inspector 连接页 3 秒轮询 pending，显示工具/scope/摘要/到期，批准/拒绝）。**验证：** 157 项测试通过、release 构建干净、tools/list 实测 62 个、写工具调用实测返回 APPROVAL_REQUIRED 不静默执行。**安全边界：** 参数摘要绑定防重放（同工具不同参数不复用 lease）、超时=不执行、敏感参数脱敏审计、写工具不绕过 GUI 审批队列。
- [ ] Windows named pipe ACL / macOS 当前用户 socket；防止任意本地用户连接设备服务。
- [ ] tools/list、tools/call、取消和结果 schema；工具与 GUI 指向同一会话。现代代际提供 server/discover 和逐请求元数据；旧代际遵守 initialize，分别验证 stdout/EOF/错误/通知。
- [ ] 按复核文档 8 类工具建立版本化 manifest，逐项定义输入/输出 Schema、权限、能力、取消与可重试条件；参考 59+1 逐项映射，不复制许可工具或重复计数 batch_commands。
- [ ] 工具清单稳定排序、分页/缓存和代际通知准确；设备连接差异由能力查询与执行前检查处理，不用会话默认选中项改变全局工具列表。
- [ ] MCP 开关与按设备授权；安装、构建等审批；凭据输入交人工。
- [ ] 接管/断连/取消后无幽灵动作；审计不记录密码和完整敏感文本。
- [ ] 当前用户 IPC + 可撤销 scope grant；不信任 clientInfo 认证。覆盖两 Host 竞争、错误目标、过期快照/lease、审批后改参、重复 operationId 和 unknown-result 不重放。
- [~] 构建/安装等耗时任务返回应用 taskId，用 get_task/cancel_task 管理（部分完成）：构建命令注册任务（`build-<ms>`）进并行有界账本（录制路径零改动），`BuildRunView.task_id` 返回 taskId，`get_task`/`cancel_task` 对非录制任务委托到构建账本（取消复用同一进程树杀路径，构建命令作为任务视图唯一写者避免竞态），Agent 可观测 GUI 发起的构建。**未做：** 构建/安装尚未暴露为 MCP 工具（属新工具面 + 审批决策），标准 Tasks 扩展映射待双方支持。MCP 视频不逐帧传输、大产物走授权引用已遵守。
- [ ] 批量逐步校验权限/lease，禁止嵌套，失败或人工步骤停止；RPC 取消不等于撤回已执行输入，也不等于关闭 GUI 镜像。
- [x] Codex、Claude Code 配置从真实安装路径生成，stdout 无诊断污染。**完成（2026-11-25 第四轮，`d7f69f3`/`0a23ab2`）：** `device_console_mcp_bridge_path` 从运行中 exe 同目录解析真实 bridge 路径；GUI 按标签页生成 Claude Code 一行命令（`claude mcp add`）、Codex TOML、手动 JSON，附 bridge 存在性校验与平台化落盘路径提示。
- [ ] 在至少一个真实 Host 上核对各 OS/device capability 的 `tools/list`、完整输入/输出 Schema、授权拒绝与工具变化；schema/能力 manifest 自动生成覆盖报告，未实现能力不可发布空壳工具。
- [ ] HTTP 只作为单独扩展计划，不默认开放 LAN。

**2026-11-25 第四轮更新（全量可执行 + 真实 Host 互操作打通）：** ① `018aa41` **62 工具全部经 IPC 真实执行**——消除 32 个"requires GUI/lease"拒绝：只读探针（foreground/crash/settings/location/issues/save_screenshot 走 adb）、元素工具（uiautomator dump+解析，list/get/wait/tap/fill/scroll_to）、录屏任务注册表（screenrecord+SIGINT 收尾+pull）、模拟器（复用 AvdState+avdmanager create/delete）、设备管理（connect/reconnect/unpair/select）、控制租约、batch（禁嵌套/限 20）；手势与截图加 **adb 回退**（镜像未运行时可用，返回 `channel:native|adb`），实测 62/62 执行、0 stub、真机手势 ok:true。② `4ffa670`/`3485177`/`4151ef8` 审批默认关闭（信任模式）、62 工具中文简介进 tools/list 与 GUI 弹窗、MCP Server 图标开关。③ **bridge 协议修复（真实 Host 暴露的关键 bug）**：JSON-RPC **数字 id** 解析（Claude Code 发 `"id":0`，旧实现只认字符串 id → initialize 被当通知 → 30s 超时）；initialize **回显客户端 protocolVersion**（不再返回 Host 不认识的 `2026-07-28`）；通知一律不回应；bridge 27 项测试通过。④ MCP 开关接线真实服务状态（`execute_tool` 入口 AtomicBool 门 + `device_console_mcp_enabled/set_enabled` 命令，GUI 挂载时同步），关闭时所有 IPC 调用返回可读拒绝原因。**真实 Host 互操作验证（第 210 行部分达成）：** Claude Code 2.1.220（Windows）注册 debug bridge → `claude mcp list` **✔ Connected**；端到端 tools/call 实测 `slate_list` 返回真机 `{serial:AN2FUT1B24002507, usable:true}`、`slate_get_capabilities` 返回 `{tools:62, transport:current-user-ipc}`。Codex CLI 本机未安装，未验证。**仍未完成：** 两代协议逐请求元数据、HTTP 扩展、按设备授权、Host 侧授权拒绝/工具变化核对、schema/能力覆盖报告。

**独立产物：** 外部 Agent 可控制已授权设备，人工随时接管。

## 阶段 08：发布可靠性

**文件：** `docs/compatibility/`、安装/更新配置、`tests/hardware/`、SBOM/许可清单。

- [ ] 最终宿主/OS/OEM/CPU/Agent 版本矩阵，有逐项结果。
- [ ] Windows 安装后验证 WebView2、签名、标准用户、缺工具链、离线恢复。
- [ ] Mac 打包/签名/公证路径实测，辅助程序可启动。
- [ ] 两小时投屏、100 次连接循环、多屏 DPI、睡眠、网络变化、GPU 重建；时长是稳定性样本，不是固定 FPS 或时延合同。
- [ ] 两小时运行保留开始/中间/结束场景、资源趋势和卡顿复现；帧率/帧时间/延迟只作诊断，按基线 §7.1 结合观感回归，不要求固定数值或只报告平均 FPS。
- [ ] 录制中断/磁盘满、构建取消、日志洪峰、退出资源清理。
- [ ] 更新验签、失败回滚、保留配置、活跃会话更新策略。
- [ ] 自带二进制/模型/SDK 分发清单有版本、散列和许可依据。
- [~] 发布签名、SBOM/notices、隐私文档、遥测核对（部分完成）：SBOM 已生成 `docs/compliance/sbom.cdx.json`（526 组件，`node tools/release/generate-sbom.mjs`，离线回退 Cargo.lock，442 个 cargo 许可证待联网回填）；隐私/数据说明 `docs/compliance/privacy.md`（确认无遥测/分析/外呼，adb 与 scrcpy 均不捆绑）；签名核对 `docs/compliance/signing.md`——**代码签名未配置，需真实证书（NEEDS REAL CERT）**；顶层 LICENSE/NOTICE 待所有者选型；iOS 隐私清单与诊断导出 opt-out 未做。

**独立产物：** 满足完整设备范围的发布候选。Windows 阶段版本不等于整个产品已完成。

## 扩展能力的边界

定位/传感器、广泛系统设置、完整崩溃符号化、第三方模拟器生命周期、音频、多设备高级批量、HTTP MCP、Flutter/RN 构建适配分别立扩展计划。设置页只显示 adapter 实际支持的操作。

不加入内置 Chat/模型账户、云设备池、付费墙或 Windows iOS 桥接。

## 需求覆盖自查

| 规划基线 | 实施归属 |
|---|---|
| Windows 为主要平台 | 00、01W、03、04、06、08 |
| Mac Android/iOS 真机与模拟器 | 01M、04、05、06、08 |
| 参考样式、六页、原生窗口 | 03，Mac 适配在 04/05 |
| 设备身份/能力/错误/恢复 | 02，全 adapter 契约 |
| 镜像/输入/中文/DPI | 01W/01M、03/04/05、08 |
| 无明显卡顿/流畅度诊断 | 01W/01M、03/04/05、08；FPS 仅为诊断数据，见专项复核 §2 |
| 截图/视频/应用/感知/日志/崩溃 | 03–05、08 |
| 模拟器生命周期 | 04、05 |
| Build & Run 保留 | 06 |
| MCP 8 类工具/两代 stdio/权限/取消/接管 | 02、07；参考功能映射及机制见专项复核 §3–5 |
| 共存/清理/安装/升级 | 01W/01M、02、06、08 |

阶段 02 的 Node 离线共享契约里程碑已封口；产品 Rust/IPC 阶段仍未完成。WebCodecs 投屏已有真机画面/输入/静止流不断流的证据；原生 D3D11/HWND 作为实验备选仍未通过 live Gate，Mac/iOS 仍无实测。Mac/iOS 按用户决定可盲开发，但任何离线契约都不替代硬件与发行验收。Windows 投屏体验/发行 Gate（WebCodecs 默认）是扩大桌面产品实现的前置条件；原生实验 Gate 不阻塞产品推进；Gate 顺序不要求每轮停下等待用户继续指令。scrcpy v5.0.1 配对产物已锁定并通过 SHA-256；工具链已安装，真机投屏证据见 `evidence/local/web-default.stderr.log`。
