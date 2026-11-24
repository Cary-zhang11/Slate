# ADR 0002: Windows Media Gate — WebCodecs Canvas 为默认产品主线，原生呈现降级为实验备选

- Status: `PARTIAL` / WebCodecs Canvas live video + input passed; native D3D11/HWND path unpassed experiment
- Date: 2026-11-19；2026-11-23 更新默认渲染决策
- Related:
  - [ADR 0001 Foundation Evidence Gates](0001-foundation-gates.md)
  - [scrcpy 官方源码、协议与许可复核](../reviews/2026-11-19-scrcpy-source-license-review.md)
  - [Windows Media Gate 实施计划](../superpowers/plans/2026-11-19-windows-media-gate.md)
  - [Windows 原生媒体实验](../../experiments/windows-media/README.md)

## Context

阶段 01W 要把 Android 真机与官方 AVD 的 scrcpy 媒体/输入链路，在 Windows 原生解码/呈现和候选桌面主窗中验证。现有离线契约测试通过，但没有真实媒体、设备、窗口嵌入或安装包证据。

2026-11-19 的只读取证确认：

- scrcpy 官方唯一仓库为 `https://github.com/Genymobile/scrcpy`。
- 官方 LICENSE 为 Apache License 2.0，版权方 Genymobile / Romain Vimont。
- 官方 `doc/develop.md` 将 client/server 协议视为内部协议；socket 数量、顺序和线上格式都可能变化，client/server 必须完全同版本，没有向前/向后兼容保证。
- 当前 `master/doc/develop.md` 自述协议版本为 4.0；联网搜索摘要同时出现 release 3.3.1；实验 README 曾记录候选 `v5.0.1` 的 tag object 与 peeled commit，但尚未完成源码审查、产物哈希和协议兼容验证。
- 本机缺少 Rust/Cargo、CMake、Windows SDK、VS2022 BuildTools 和常见路径下的 scrcpy 产物。ADB 35.0.2 仅存在版本证据，未启动 server、未枚举设备。

## Decision

1. **v5.0.1 仅锁定为 Gate 实验候选。** 已记录官方 tag object、peeled commit、Win64 配对产物、SHA-256 与版本输出；在 Tauri 嵌入、焦点/DPI、ADB 共存和安装包证据齐备前，不作为产品可分发依赖。
2. **版本资产必须成组固定。** 一旦选择，必须在 `evidence/manifests/windows-media-dependencies.json` 记录：官方仓库 URL、tag、tag object、peeled commit、client/server 二进制 SHA-256、协议文档 commit、支持的 Android 范围、编解码器集合、来源记录时间和复核人/流程。
3. **client/server 必须完全同版本。** 不允许混用不同 tag、commit 或来源的 client/server。版本不匹配时直接拒绝启动，不降级为“尽量兼容”。
4. **协议假设绑定 commit。** 握手、socket 顺序、metadata、视频头、旋转、控制序列化和断开清理只在所选 commit 的文档与源码范围内成立。升级必须重跑 Gate 的协议回归清单。
5. **发行依赖须先合规可分发。** 若打包或分发 scrcpy 组件，必须保留 Apache-2.0 LICENSE、版权/归属声明；有修改时标明变更；若上游存在 NOTICE 则包含相关声明；产品不得以 Genymobile/Romain Vimont 背书名义使用其商标。
6. **Tauri、解码后端和原生呈现方式仍未定案。** 只有 real live stream 在候选主窗、焦点/DPI、ADB 共存和安装包证据齐备后，才在本 ADR 写入 `PROCEED / REVISE / NO-GO`。
7. **Windows Native Media Gate 保持 `BLOCKED`。** 缺少构建链与可审查的 scrcpy 版本资产时，不扩大桌面产品实现；共享离线契约可继续，但不能替代硬件和发行证据。
8. **不再直接重父级 scrcpy/SDL 顶层窗口。** 2026-11-20 已验证该路径在 Tauri 主窗中不稳定：先改样式会返回 Win32 错误 87；先 SetParent 可成功但 scrcpy/SDL 窗口消失或进程退出。后续采用宿主可控的渲染方向；SetParent 命令仅保留为诊断入口，不作为产品路径。
9. **WebCodecs Canvas 为已验证路径（2026-11-20 一度降为备选，2026-11-23 恢复为默认主线，见 Decision 12）。** 2026-11-20 用户截图确认 scrcpy v5.0.1 的 H.264 流已通过 Tauri event 进入前端 `VideoDecoder`，并绘制到主窗内嵌 canvas；scid `75ef5540`、端口 `56735`，证据见 `evidence/manifests/native-media-gate-webcodecs-2026-11-20.json`。这不是原生 HWND/GDI 呈现通过；原生 surface 路径当前显示白色，仍保持未通过。2026-11-20 曾确认恢复原方案（Decision 11），但该结论已于 2026-11-23 被 Decision 12 撤销。
10. **控制输入按 v5.0.1 源码编码。** 已新增 `crates/host-windows/src/scrcpy_control.rs`，按 big-endian 布局编码 keycode/text/touch/back 消息；运行时启用 `control=true` 并接收第二条 scrcpy socket，前端 canvas 指针、文本输入面板与返回/主页/最近按钮转换为真实控制消息。协议单测通过；运行时还跟踪活跃 touch/key，并在停止或断开时补发 `UP` 消息，释放单测通过。HOME 键真机注入已验证：设备从应用页返回桌面，scid `436ad918`、port `56831`，截图哈希与细节见 `evidence/manifests/scrcpy-v5-control-channel-2026-11-20.json`；触摸滑动注入也已验证，桌面从第一页切换到第二页，scid `06b33ce4`、port `50506`；ASCII 文本注入已真机验证，探测字符串进入聚焦输入框并由 UIAutomator 回读；非 ASCII 文本已改为 scrcpy `TYPE_SET_CLIPBOARD` 设备剪贴板方案并写入单测，但尚未真机验证；IME 组合仍待设备验证。
11. ~~**恢复宿主原生呈现为产品主线，WebCodecs Canvas 为 fallback。**~~ **已被 Decision 12 撤销，仅保留为历史。** 用户 2026-11-20 曾确认按原方案推进：主线为 scrcpy H.264 → Rust host 原生解码 → 宿主拥有的 D3D11/DirectComposition 或等价原生表面 → Tauri 主窗。2026-11-23 原生会话虽在主窗启动且不再回退，但画面黑屏、点击穿透和窗口对齐问题持续，原生可见画面 live Gate 未通过。

12. **采用 WebCodecs Canvas 为当前默认/产品主线，原生 D3D11/HWND 降级为未通过 Gate 的实验备选。** 用户 2026-11-23 决定「还是用 web 吧」，撤销 Decision 11。主线变为 scrcpy H.264 → Rust 收包经 Tauri event → 前端 `VideoDecoder` → WebView 内 canvas 呈现；控制继续走 scrcpy control socket，canvas 指针事件走 DOM，天然贴合手机框，无需独立原生窗口。原生窗口/DPI/鼠标注入实验全部还原，仅保留静止屏幕 500ms 超时 + 累积式收包修复（WebCodecs 共用收包循环）。`USE_NATIVE_RENDERER = false`（`MirrorPanel.tsx`）使原生路径仅作为实验开关，非实验不开启。真机证据：`evidence/local/web-default.stderr.log` 显示 h264 1080x2340 流已连接、`decoded=0 presented=0`、无 `native surface created`、包数增长到 800 且无 `stream stopped`、`native touch: action=down/up` 完整。已接受的代价：base64 + Tauri IPC 开销、JS 主线程调度、浏览器解码器能力差异、Mac WKWebView 未验证；这些不再是切回原生的理由。原生 Gate 不阻塞产品推进；若未来重开原生实验，须另立 Gate，且不得把 WebCodecs 通过记为原生 HWND/GDI/D3D11 通过。

## Consequences

- 正向：避免依赖动态 `master`、错误版本号、第三方下载站或未验证协议；发布时许可与来源可追溯。
- 代价：在工具链和 scrcpy 资产被授权/提供前，真实媒体 Gate 无法推进；离线实验只能继续做不依赖设备与安装的契约。
- 风险：若某个候选版本无法合法再分发、client/server 无法配对或协议与实现不符，必须回到候选选择，不得临时混用产物。

## Required Evidence Before Reopening This Decision

1. `evidence/manifests/windows-media-dependencies.json` 从 `BLOCKED` 更新为具体版本，且所有哈希可复核。
2. 官方 LICENSE 与 NOTICE（若存在）已归档到可分享依赖清单或 SBOM/notices 计划中。
3. 选定 commit 的 `develop.md`、`video.md`、`keyboard.md` 等文档已本地固定，协议回归清单已写出。
4. Rust/CMake/Windows SDK 或经证据选择的等价构建链可用；不通过默认安装获得。
5. 至少一个明确授权的 Android 真机和官方 AVD 可用于 live stream、输入、恢复和卡顿场景。
6. 候选原生表面/桌面壳在真实主窗与安装包中通过 Task 6–9，才写入最终架构决策。

## Reconsideration Triggers

- 选定版本 client/server 版本或哈希不一致。
- 官方文档与实现在选定 commit 上互相矛盾。
- Windows 原生表面无法满足焦点、DPI、遮挡或恢复要求。
- ADB 共存会破坏用户已有 Android Studio/其他客户端状态。
- 许可/发布约束不允许按计划打包 scrcpy 组件。
- 用户改变 Windows/Android 设备范围或首发平台优先级。
- WebCodecs 主线在长时运行、高速动画、多设备或 Mac WKWebView 上暴露不可接受的解码/调度/内存问题；此时应重新评估渲染架构，而不是默认回退到未通过 Gate 的原生 D3D11/HWND 路径。

## Current State

`PARTIAL`：**WebCodecs Canvas 为当前默认/产品主线（Decision 12），原生 D3D11/HWND 为未通过 Gate 的实验备选。** 已完成只读来源、许可、协议和本机工具链核查；Node 离线契约全量 324/324 通过。2026-11-20 已锁定 scrcpy v5.0.1 实验产物并做外挂窗口诊断；Tauri 主窗直接重父级 scrcpy/SDL 顶层窗口判定不可行（Decision 8）。2026-11-20～23 曾按 Decision 11 尝试原生 decode/render 主线：renderer mode、D3D11 presenter、H.264 MFT 解码接入与 WebCodecs fallback 均实现并通过编译/单测；`0x887A0001`（`DXGI_ERROR_INVALID_CALL`）经本机探针定位为视频表面子窗口的 `WS_EX_TOPMOST`，已移除并改用 `HWND_TOP`，由单测 `video_surface_ex_style_avoids_topmost_which_breaks_dxgi_swap_chain` 和真实 HWND 端到端测试 `create_surface_under_initializes_presenter_for_real_hwnd` 锁定。但 2026-11-23 真机反馈原生会话启动（`原生真机视频已启动 · 50cef7fc · 主机端口 51024`）后画面仍黑屏，live Gate 失败；窗口对齐、DPI、点击穿透（down 丢失/move+up）问题持续，实验路径被放弃。**2026-11-23 用户决定「还是用 web 吧」（Decision 12）：WebCodecs Canvas 升级为默认主线，原生实验改动全部还原，仅保留静止屏幕 500ms 超时 + 累积式收包修复。** 真机证据 `evidence/local/web-default.stderr.log`：h264 1080x2340 流已连接、`decoded=0 presented=0`、无 `native surface created`、包数增长到 800 且无 `stream stopped`、`native touch: action=down/up` 完整、画面贴合手机框。控制消息编码和 UI 接线（Decision 10）继续沿用：HOME 键、触摸滑动与 ASCII 文本注入已在真机验证；非 ASCII 文本设备剪贴板方案已实现并用户手动反馈可用，但证据尚未固化；IME 组合、呈现延迟/观感、长时流畅度、WebCodecs 已知代价（base64+IPC 开销、JS 主线程调度、浏览器解码器差异、Mac WKWebView 未验证）、DPI/多屏、ADB 共存与安装包仍未验证。下一步按阶段 01W 的 WebCodecs 主线 Gate 推进，原生路径不再作为前置条件。
