# ADR 0004: 重开 Windows 原生呈现 — DirectComposition 合成替代 owned popup

- Status: `ACTIVE` / 止损点（空白页验证）已通过，进入第 3 步接入真实视频；完整 Gate 清单尚未全过
- Date: 2026-11-26
- Related:
  - [ADR 0001 Foundation Evidence Gates](0001-foundation-gates.md)
  - [ADR 0002 Windows Media Gate](0002-windows-media.md)（Decision 12 为本次重开的对象）
  - [DirectComposition 单层视频呈现设计](../superpowers/specs/2026-11-26-directcomposition-video-design.md)

## Context

ADR 0002 Decision 12（2026-11-23）以「还是用 web 吧」为由，把 WebCodecs Canvas 定为产品主线，原生 D3D11/HWND 降为未通过 Gate 的实验备选。当时的原生实现把画面放在 owned popup 顶层窗里，原因是 `WS_CHILD` 子窗口会被 WebView2 的 DirectComposition 覆盖（Windows airspace）。该实现失败的直接表现是黑屏、点击穿透与窗口对齐错误。

但 owned popup 方案带来一组架构性缺陷，与实现质量无关：

- 视频窗恒在最上层，页面菜单、弹层、Toast 永远被它盖住，无法通过调参修复。
- 跟随宿主窗口依赖父窗子类化与手动 `SetWindowPos`，Z 序、最小化、Alt-Tab 都需手工维护。
- 覆盖层必须自己接收鼠标（跨进程 `HTTRANSPARENT` 对 WebView2 不成立），导致键盘、滚轮、鼠标分属两套输入机制。

Decision 12 同时写明：「若未来重开原生实验，须另立 Gate，且不得把 WebCodecs 通过记为原生 HWND/GDI/D3D11 通过。」本 ADR 即该重开动作。

技术前提已核实：

- `webview2-com-sys 0.39.1` 提供 `CreateCoreWebView2CompositionControllerWithOptions`、`SetRootVisualTarget`、`SendMouseInput`、`SendPointerInput`。
- wry 0.57.3 无任何合成模式引用，只调用 `CreateCoreWebView2Controller(hwnd)`；改动可收敛为其 `create_controller()` 增加合成分支。
- 主窗当前为 `decorations: false`（自绘标题栏），无需处理原生非客户区与网页拼合。

## Decision

1. **重开 Windows 原生呈现实验，呈现方式改为 DirectComposition 合成。** 视频与 WebView2 并入同一棵 `IDCompositionDevice` 树：视频 visual 在下，WebView2 合成控制器在上且背景透明。废弃 owned popup 作为产品方向，仅保留为运行时回退。
2. **WebCodecs 在合成路径通过 Gate 前仍是默认主线。** 本 ADR 不改变产品默认行为；合成路径只能由 `DEVICE_CONSOLE_RENDERER` 显式开启。Decision 12 的「默认走 WebCodecs」继续有效，被替代的只是「原生呈现只能以 owned popup 形式存在」这一隐含前提。
3. **不得把 WebCodecs 的通过记为合成路径的通过。** 沿用 Decision 12 的隔离要求。合成路径须独立通过本 ADR 第 6 条所列 Gate。
4. **抽 `VideoPresenter` 抽象，popup 保留为回退实现。** 业务代码只依赖该抽象，不感知具体呈现方式。选择顺序为合成 -> popup -> WebCodecs，逐级回退并记录 `fallback_reason`。该抽象对将来可能的 WinUI 3 方案同样适用。
5. **坐标语义改为前端上报 CSS 像素。** DirectComposition visual 使用 DIP 并随显示器缩放，由合成层处理 DPI；popup 回退分支在 Rust 侧自行乘以 DPI。
6. **合成路径的 Gate 清单**（通过前不得改默认）：
   1. 中文输入法：组字、候选框位置、上屏。
   2. 页面弹层盖住视频。
   3. 拖动、缩放窗口时视频不滞后。
   4. 100/125/150/200% DPI 与混合 DPI 多屏，坐标一致。
   5. UIA 树可读，现有端到端脚本仍可运行。
   6. 回退链：人为令合成失败，确认落到 popup，且 `fallback_reason` 正确。
   7. 触摸、按键、文本注入可用，失焦释放与断连清理不变。
   8. 坐标一致性（独立验证）：各 DPI 档位下视频四角与中心点击，设备端落点与视觉位置一致；旋转、zoom、跨屏后重复。
   9. 手势等价：左键拖动、右键返回、中键主页、滚轮四项与现有原生覆盖一致。中键须先补 `onAuxClick`。
7. **macOS 一并实现，只写不验。** NSView/CAMetalLayer 叠放，用 `cfg(target_os = "macos")` 隔离，状态标 `UNVERIFIED`，不得计入任何 Gate 通过。WKWebView 透明需 `macOSPrivateApi`，影响 App Store 上架，当前面向本地分发，须在后续发布评估中重审。
8. **止损点定在空白页验证。** 第 2 步（fork wry 后在空白页验证透明 WebView2 盖在交换链上可点可输入）若失败，或中文输入在合成模式下无法解决，则停止本方案并重新评估 WinUI 3 方向，不在原路径上继续投入。第 1 步的 `VideoPresenter` 抽象对两条路线均有价值，不视为沉没成本。

## Consequences

- 正向：消除 airspace 带来的架构性缺陷，页面弹层自然盖住视频，Z 序/最小化/Alt-Tab 由系统处理；视频链路（收包、硬解、呈现）与现有原生一致，无性能回退。
- 代价：触摸输入相对现有原生覆盖多一次 IPC（DOM -> invoke -> Rust），滚轮与键盘与现状持平。该开销量级尚未实测，须在实现第 2 步测量；若不达标，改用「弹层打开时前端通知宿主接管输入」的布尔开关方案。
- 代价：需长期维护 wry fork，跟进上游。`tauri-runtime-wry` 是否也需 fork 尚未最终确认。
- 风险：IME 与合成控制器的配合最不确定，是决定本方案成败的环节。
- 风险：坐标一致性。上报语义变更后，缩放、旋转、跨屏、zoom 组合下易出现落点偏差，且用户会误判为「延迟」或「不同步」。
- 风险：macOS 侧代码无任何运行时验证，可能存在大量运行期问题。

## Reconsideration Triggers

- 空白页验证阶段中文输入无法解决，触发第 8 条止损。
- 触摸延迟实测证明不可接受，转布尔开关方案或重新评估整体方向。
- wry 上游引入合成模式支持，可撤销 fork。
- 合成路径在长时运行、多设备或高频动画下暴露不可接受的呈现问题。
- macOS 需上架 App Store，`macOSPrivateApi` 成为阻断项。

## Current State

`ACTIVE`（2026-11-27）：第 8 条止损点——空白页验证 8 项全部通过（证据 `evidence/local/dcomp-manual-verify.png`，记录于 `docs/superpowers/reviews/2026-11-26-dcomp-blank-verification.md`）。含最关键的 IME 三项：组字、候选框位置正确（紧跟输入框）、上屏 `compositionend` 正常。此前修复三个阻断 bug：DComp target/root 生命周期、WebView2 visual 后补 Commit、合成模式点击后 `MoveFocus` 打通键盘。产品默认仍为 WebCodecs Canvas（ADR 0002 Decision 12 有效）。阶段 1 `VideoPresenter` 抽象与阶段 2 fork wry 基线已完成。下一步接入真实视频，随后补齐剩余 Gate：DPI 多档（第 4 项）、UIA（第 5 项）、回退链（第 6 项）、坐标一致性独立验证（第 8 项），以及中键 `onAuxClick`（第 9 项）。
