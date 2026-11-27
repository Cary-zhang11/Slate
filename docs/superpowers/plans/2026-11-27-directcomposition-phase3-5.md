# DirectComposition 视频呈现 — 阶段 3~5 实现计划

> **For agentic workers:** 使用 superpowers:executing-plans 逐任务执行，步骤用 `- [ ]` 跟踪。

**Goal:** 把真实原生视频从 popup 窗口迁到 DirectComposition 合成树（视频 visual 在下，透明 WebView2 visual 在上），完成输入、IME、UIA、DPI，并补 macOS 代码（UNVERIFIED）。

**Spec:** `docs/superpowers/specs/2026-11-26-directcomposition-video-design.md`
**前置计划:** `docs/superpowers/plans/2026-11-26-directcomposition-phase1-2.md`
**ADR:** `docs/adr/0004-windows-native-reopen-directcomposition.md`

---

## 范围与前提

本计划覆盖 spec 第 9 节第 3、4、5 步。架构不重新设计，全部沿用 spec 第 5~7 节。

**空白页实验已确认的约束（实现时必须照做，不得重新踩坑）：**

| # | 约束 | 来源 |
|---|---|---|
| C1 | `IDCompositionTarget` 与根 visual 必须由长生命周期结构体持有，释放即整窗透明 | 提交 3cd21f6 |
| C2 | `SetRootVisualTarget` 与 `NavigateToString` 之后必须对同一个 `IDCompositionDevice` 调 `Commit` | 提交 528f70c |
| C3 | 合成模式 WebView2 无子窗口，鼠标按下时须 `MoveFocus(PROGRAMMATIC)` 再 `SendMouseInput`，否则键盘不路由 | MoveFocus 修复提交 |
| C4 | 微软拼音候选框位置在合成控制器下正确（实验已见）；仍须按 Gate 1 完整验证组字与上屏 | 实验截图 |
| C5 | `IDCompositionVisual` 无 `SetSize`，尺寸由 content 决定 | Phase 2 排查 |

**现状基线（已核实）：**

| 事实 | 位置 |
|---|---|
| 渲染核心 `D3d11Presenter`，`new(hwnd,w,h)`；依赖 hwnd 仅 4 处（参数、空指针校验、`CreateSwapChainForHwnd`、报错文案） | `crates/host-windows/src/d3d11_presenter.rs:53-107` |
| `kind()` 目前硬编码 `Popup` | `d3d11_presenter.rs:399` |
| `host-windows` 的 windows 0.62.2 没有 `Win32_Graphics_DirectComposition` feature | `crates/host-windows/Cargo.toml` |
| `src-tauri` 用 windows-sys 0.61，无 DComp | `apps/desktop/src-tauri/Cargo.toml` |
| wry `create_controller` 只走 HWND 控制器；容器窗口 `create_container_hwnd` 为 `WS_CHILD`；父窗子类化处理 WM_SIZE/SETFOCUS/MOVE | `vendor/wry/src/webview2/mod.rs:194,407,1349` |
| `tauri-runtime-wry 2.12.5` 只用 `WebViewBuilder` 与 `ICoreWebView2Controller` 类型，不创建 controller；其 `add_GotFocus` 监听依赖 `ICoreWebView2Controller` | `tauri-runtime-wry lib.rs:4740,5190,5350` |
| 渲染模式 `RendererMode`、环境变量 `DEVICE_CONSOLE_RENDERER` | `video_surface.rs:47-69` |
| popup 创建/销毁/呈现/resize/回退原因 | `video_surface.rs:1544,1625,1130,1694,1780,448` |
| 前端上报矩形（物理像素，`dprScale`）与原生开关 | `MirrorPanel.tsx:46-56,171-174,492-495` |
| 无 `onAuxClick` | `MirrorPanel.tsx` |
| 主窗无 `transparent` 配置，`decorations:false` | `tauri.conf.json:12-24` |
| 无 UIA 端到端脚本；macOS crate 无解码/呈现代码 | 全仓检索 |

**关键设计决策（需在 Task 7 前定稿）：共享 DComp 上下文放哪。**

采用「桥接 crate」：新建 `crates/composition-shared`，只含全局合成上下文（D3D11 device、DComp device、target、根 visual、视频 visual、网页 visual），依赖 windows 0.62.2。wry fork 与 `host-windows` 都依赖它，wry 不依赖业务 crate，`src-tauri` 不必碰 DComp 类型。理由：DComp 要求 visual 与交换链属同一 device，且两端创建时机不同（WebView2 在启动时，视频在点投屏时）。

**隔离原则：** 全部新路径由 `DEVICE_CONSOLE_RENDERER=composition` 显式开启，默认行为不变，WebCodecs 仍是主线（spec 第 3 节）。

**测试策略：** 前端无单测框架，不引入。Rust 用 `cargo test`；需要真实窗口/GPU 的用真实 HWND 端到端测试；人工项在提交说明写明已做/未做。

---

# 阶段 3：接入真实视频

## Task 7: 先收尾阶段 2 记录

**Files:** `docs/superpowers/reviews/2026-11-26-dcomp-blank-verification.md`、`docs/adr/0004-windows-native-reopen-directcomposition.md`

- [x] **已完成**（提交 a8f64b7）：8 项全过，ADR 0004 转 ACTIVE。

## Task 8: 新建桥接 crate

**Files:** 新建 `crates/composition-shared/{Cargo.toml,src/lib.rs}`；修改根 `Cargo.toml` members。

**审核修正（初始化时机）：** tauri 2.12.7 `app.rs:2690-2698` 先按配置建窗口与 webview，再执行用户 `setup`，故不能在 `setup` 里初始化。改为两段式：应用在 `run()` 开头调 `enable()` 只打开开关；wry 创建 controller 时调 `get_or_init(parent_hwnd)` 以主窗 HWND 惰性建树。只绑定第一个调用的 HWND，其他窗口返回 `None` 回落 HWND 模式。

- [ ] **Step 1: 写失败测试。** 未 `enable()` 时 `get_or_init` 返回 `None`；`enable()` 后对真实隐藏窗口返回 `Some`；对第二个 HWND 返回 `None`；`get()` 返回已建上下文。
- [ ] **Step 2: 实现。** 全局 `Mutex<Option<CompositionContext>>`，结构体 `unsafe impl Send/Sync` 并写明线程规则。字段 `parent_hwnd, d3d_device, d3d_context, dcomp_device, target, root, video_visual, web_visual`。建树顺序复用实验程序：D3D11 device（BGRA_SUPPORT）→ `DCompositionCreateDevice2(&dxgi_device)` → `CreateTargetForHwnd(hwnd, true)` → 根 visual → `video_visual`、`web_visual`（web 在上）→ `Commit`。所有 COM 对象存进结构体（C1）。
- [ ] **Step 3:** windows 依赖 features 与实验 Cargo.toml 一致。非 Windows 目标整个 crate 用 `cfg(windows)` 隔离。
- [ ] **Step 4:** `cargo test -p composition-shared`，提交。

**线程约束：** `get_or_init` 与 `commit()` 在主 UI 线程调用。视频线程只用 `d3d_device`/`d3d_context` 渲染与 `Present`，不调 `Commit`，需要时经 `run_on_ui_thread`（`video_surface.rs:82`）。

## Task 9: wry fork 合成分支（只做 UI，不接视频）

- [x] **已完成**（提交 56827ab、b46b2a3、d3d179f）。2026-11-27 人工门禁通过：合成模式生效（无回落日志），按钮、英文输入、中文组字/候选位置/上屏、标题栏拖动、边缘缩放、最小化恢复、悬停光标全部正常。主窗无 `WS_EX_NOREDIRECTIONBITMAP` 时合成叠加正常。`cargo test -p device-console-app --lib` 仍为既有 `STATUS_ENTRYPOINT_NOT_FOUND`，其余全绿。

**Files:** `vendor/wry/Cargo.toml`、`vendor/wry/src/webview2/mod.rs`、根 `Cargo.toml`、`apps/desktop/src-tauri/Cargo.toml`

- [ ] **Step 1: 接线。** 根 `Cargo.toml` 加 `[patch.crates-io] wry = { path = vendor/wry }`；wry 加对 `composition-shared` 的 Windows 可选依赖，feature 名 `composition`。先单独提交接线，确认 `cargo build -p device-console-app` 仍通过且行为不变。
- [ ] **Step 2: 合成分支。** 在 `create_controller`（`mod.rs:407`）旁新增 `create_composition_controller(container_hwnd, ...)`，用 `ICoreWebView2Environment10::CreateCoreWebView2CompositionControllerWithOptions`（无 Env10 时退 `Environment3`），背景色、隐身、profile 选项照抄现有逻辑。仅非子 webview（`!is_child`）且 `claim_web_visual(parent)` 成功时走合成；HWND 模式 controller 无法事后转换，必须在创建入口分叉（spec 第 5 节）。
- [ ] **Step 3: 挂接。** `SetRootVisualTarget(web_visual)` 后 `commit()`（C2）；`NavigateToString/Navigate` 后再 `commit()` 一次。`InnerWebView.controller` 存 cast 得到的基础 `ICoreWebView2Controller`，`tauri-runtime-wry` 的 `controller()`、`add_GotFocus` 不受影响。
- [ ] **Step 4: 容器窗口保留（审核修正）。** 不删容器：`reparent`、`set_visible`、`bounds`、`Drop`、JS `window.close`（`mod.rs:722`）、主线程派发（`:1329`）都依赖它。合成树 `topmost=true` 盖在子窗口之上，容器不可见但仍是鼠标命中目标，坐标与 controller bounds 同为容器客户区物理像素。
- [ ] **Step 5: 容器子类化转发输入。** 合成模式给容器 `SetWindowSubclass`，refdata 持有合成 controller。处理：`WM_MOUSEMOVE/L/M/R/XBUTTON*/DBLCLK/WHEEL/HWHEEL/MOUSELEAVE` → `SendMouseInput`（kind 数值即 WM 值，虚拟键取 `LOWORD(wparam)`，滚轮/X 键 mouseData 取 `HIWORD(wparam)`，滚轮坐标先 `ScreenToClient`），按下时 `MoveFocus`（C3）并 `SetCapture`，全部松开 `ReleaseCapture`，移动时 `TrackMouseEvent` 以获得 LEAVE；`WM_SETCURSOR`（HTCLIENT）取 controller `Cursor`；`WM_SETFOCUS` → `MoveFocus`；`WM_NCDESTROY` 释放 refdata。父窗子类化（`:1349`）不改。
- [ ] **Step 6: 初始化时机（审核修正）。** tauri 2.12.7 先建配置窗口再跑 `setup`，故在 `run()` 开头按 `DEVICE_CONSOLE_RENDERER=composition` 调 `composition_shared::enable()`，wry 在创建主窗 webview 时惰性建树。
- [ ] **Step 7: 自动验证。** `cargo build -p device-console-app` 通过；默认模式（不设环境变量）行为不变，`cargo test -p device-console-app` 全绿。
- [ ] **Step 8: 人工验证（风险最高，独立门禁）。** 设置 `DEVICE_CONSOLE_RENDERER=composition` 启动：主 UI 完整显示、按钮可点、输入框可打字、中文输入候选框位置正确、窗口缩放无错位、最小化恢复正常。**此步不通过则不得进入 Task 10。**
- [ ] **Step 9: 提交**，说明已做与未做的人工项。

**止损：** Step 8 的中文输入或焦点问题限时一次排查，无果回到 spec 第 9 节止损条款。

## Task 10: D3d11Presenter 拆分交换链创建

**Files:** `crates/host-windows/src/d3d11_presenter.rs`、`crates/host-windows/Cargo.toml`

- [ ] **Step 1:** Cargo.toml 增 `Win32_Graphics_DirectComposition` feature 与对 `composition-shared` 的依赖（Windows）。
- [ ] **Step 2: 失败测试。** `from_parts` 构造的 presenter 报告 kind 为传入值；`D3d11Presenter::kind()` 随模式返回 Popup 或 Composition。
- [ ] **Step 3: 重构。** 抽出 `from_parts(device, context, swap_chain, width, height, kind)`；`new(hwnd,...)` 改为调用它，行为不变。新增 `new_composition(width,height)`：沿用自建 D3D11 device（DComp 的渲染 device 只用于 DComp surface，交换链可来自任意 device；presenter 保持自包含、线程独立。此点未实测，Task 11 Step 6 首帧验证；不成立则改用共享 device），`IDXGIFactory2::CreateSwapChainForComposition`，flip model，`ALPHA_MODE_IGNORE`（视频不透明；若 Step 6 验证显示异常再评估 PREMULTIPLIED）。`kind` 字段化，替换 `:399` 硬编码。
- [ ] **Step 4:** 渲染核心（pipeline、planes、RTV、`present_nv12`、`resize`）一行不改。`cargo test -p device-console-host-windows` 全绿。
- [ ] **Step 5:** 提交 `refactor(host-windows): 拆分交换链创建，支持合成交换链`。

## Task 11: CompositionPresenter 与 video_surface 接入

**Files:** `crates/host-windows/src/presenter.rs`、`apps/desktop/src-tauri/src/video_surface.rs`、`apps/desktop/src-tauri/src/lib.rs`

- [ ] **Step 1:** 在 `presenter.rs` 补 `attach/detach/set_rect` 能力：`set_rect(x_dip, y_dip, w_dip, h_dip)` 设 `video_visual` 偏移与裁剪（`IDCompositionRectangleClip`），再经 UI 线程 `Commit`。方法加默认实现，popup 实现不受影响。先写 trait 对象调度测试。
- [ ] **Step 2: 新增创建路径。** 在 `video_surface.rs` 的 `create_surface_under`（`:1544`）旁新增 `create_composition_surface`：不建 popup 窗口、不装 parent tracker（`install_parent_tracker` 在 `:400`）、不 arm `SURFACE_INPUT`；`D3d11Presenter::new_composition` → `video_visual.SetContent(swap_chain)` → `Commit`；presenter 装箱进 `state.presenter`。
- [ ] **Step 3: 回退链。** 模式为 composition 时：合成失败 → `set_fallback_reason("composition: <原因>")` → 走 popup；popup 失败 → 走 WebCodecs。原因字符串使用 `PresenterKind::label()`，状态栏显示当前渲染器。
- [ ] **Step 4: 销毁与 resize。** `destroy_current`（`:1625`）合成分支：停流、清 presenter、`video_visual.SetContent(None)`、`Commit`，不 `DestroyWindow`。两处 resize 调用点（`:1694`、`:1780`）合成分支：`ResizeBuffers` + `set_rect`。
- [ ] **Step 5: 渲染模式。** `RendererMode` 增 `NativeComposition`；`renderer_mode_from_env`（`:55`）识别 `composition`；`get/set_renderer_mode` 命令同步。
- [ ] **Step 6: 自动测试。** 真实 HWND 端到端测试：`CompositionContext::init` + `new_composition` + 一帧 2x2 NV12 `present_nv12` 成功。回归 `cargo test -p device-console-app`。
- [ ] **Step 7: 人工冒烟。** 真机连接后：画面显示、页面菜单/弹层盖住视频（Gate 2）、拖动缩放视频跟随不滞后（Gate 3）、断连后无残影。
- [ ] **Step 8:** 提交。

**阶段 3 完成判据：** Gate 2、3 通过，默认模式零行为变化，回退链可触发。

---

# 阶段 4：输入、IME、UIA、DPI

## Task 12: 坐标语义改为 CSS 像素（spec 第 6 节）

**Files:** `MirrorPanel.tsx`、`useMedia.ts`、`video_surface.rs`

- [ ] **Step 1:** 命令参数增加 `dpr: f64`。composition 路径 Rust 侧直接把 CSS 像素当 DIP；popup 回退路径在 Rust 侧乘 dpr。先写 Rust 单测：同一矩形在两条路径下换算结果。
- [ ] **Step 2:** 前端：`dprScale`（`MirrorPanel.tsx:56`）在 composition 模式下不乘 dpr，两处调用（`:171-174`、`:492-495`）按模式分支，并上报 `window.devicePixelRatio`。
- [ ] **Step 3:** 提交。

## Task 13: DOM 输入路径与手势等价（spec 第 7 节）

- [ ] **Step 1:** 视频区在 composition 模式下为透明 DOM 元素，复用现有 `onPointerDown/Move/Up`、`onWheel`、`onContextMenu`。
- [ ] **Step 2:** 补 `onAuxClick`：中键（`button===1`）调用 `tapKey(3)`（HOME），并 `preventDefault` 阻止自动滚动。popup 模式保持原样。
- [ ] **Step 3:** 不得复用 `surface_proc/surface_mouse`（`video_surface.rs:215-266`），仅 popup 回退使用。
- [ ] **Step 4:** 测量触摸延迟：DOM `pointerdown` 到控制 socket 发出，≥50 样本，记录 p50/p95，明确写出测的是哪一段。不达标时改采 spec 第 7 节的布尔开关方案，不预先实现。
- [ ] **Step 5:** 提交。

## Task 14: 焦点释放与断连清理

- [ ] **Step 1:** 失焦时调用 `native_release_inputs`（已有命令），确认合成路径下窗口失焦事件仍能触发（`add_GotFocus` 依赖基础 controller，见 Task 9 Step 3）。
- [ ] **Step 2:** 断连清理沿用现有逻辑，加合成分支不残留 `SetContent`。
- [ ] **Step 3:** 人工验证 Gate 7：触摸、按键、文本注入可用，失焦释放与断连清理不变。提交。

## Task 15: IME 完整验证与候选框位置

- [ ] **Step 1:** 在主应用 composition 模式下复测空白页第 5~7 项：组字下划线、候选框贴近输入框、上屏触发 `compositionend`。
- [ ] **Step 2:** 若候选框位置偏移，在宿主处理 IME：监听 WebView2 光标矩形，通过 `ImmSetCandidateWindow` 或 `ImmSetCompositionWindow` 设位置。先收集现象，再决定，不预写。
- [ ] **Step 3:** 记录输入法名称与版本、结果，提交。

## Task 16: UIA 桥接与端到端脚本

- [ ] **Step 1:** 核实合成模式下 UIA 树是否可读：用 Inspect 或 PowerShell `System.Windows.Automation` 遍历主窗，记录是否能看到 WebView 内元素。仓库没有现成 UIA 脚本，需新建 `tools/uia-smoke.ps1` 作为基线。
- [ ] **Step 2:** 若不可读，在宿主窗口过程处理 `WM_GETOBJECT`，把请求转给 composition controller 的 `UIAProvider`。
- [ ] **Step 3:** 现有 `tools/test-native-media.ps1` 在 composition 模式下能跑通。Gate 5 通过后提交。

## Task 17: DPI 与坐标一致性（Gate 4、8）

- [ ] **Step 1:** 100/125/150/200% 与混合 DPI 多屏：视频画面四角与中心点击，设备落点与视觉一致。
- [ ] **Step 2:** 旋转、zoom 变化、跨屏拖动后重复。任一失败为阻断项。
- [ ] **Step 3:** Gate 6 回退链：人为令合成失败，确认落到 popup 且 `fallback_reason` 正确。
- [ ] **Step 4:** 把 Gate 1~9 结果写入 `docs/superpowers/reviews/`，更新 ADR 0004，提交。

**阶段 4 完成判据：** Gate 1~9 在 Windows 上逐项记录，未通过项明确写阻断或可接受。

---

# 阶段 5：macOS（并行，不阻塞，UNVERIFIED）

## Task 18: macOS 呈现与解码代码

**Files:** `crates/host-macos/`，全部 `cfg(target_os = macos)` 隔离。

- [ ] **Step 1:** 新增 `NsViewPresenter`：窗口 contentView 中 `CAMetalLayer` 视图置于 WKWebView 之下；WKWebView 背景透明（需 Tauri `macOSPrivateApi`，在文档记录对上架的影响）。
- [ ] **Step 2:** 新增 VideoToolbox H.264 解码（现 `h264_decoder.rs` 基于 Media Foundation，无法复用）。输出对应 `Nv12Frame`。
- [ ] **Step 3:** 只保证 `cargo check --target aarch64-apple-darwin` 能通过（若本机无目标则注明未执行），所有状态标 `UNVERIFIED`，不得宣称通过任何 Gate。
- [ ] **Step 4:** 提交。

---

## 自查

| Spec 要求 | 对应任务 |
|---|---|
| 第 5 节合成树与 wry 补丁 | Task 8、9、10、11 |
| 第 6 节 DPI 语义 | Task 12、17 |
| 第 7 节输入分流与手势等价 | Task 13、14 |
| 第 8 节 macOS | Task 18 |
| 第 9 节触摸延迟测量 | Task 13 Step 4 |
| 第 10 节 Gate 1~9 | Task 7、11、15~17 |

**已知缺口与风险（如实记录）：**
- 主窗创建时机已核实（tauri 先建窗口后跑 setup），已改为惰性建树。
- 主窗未设 `WS_EX_NOREDIRECTIONBITMAP`（tauri 无此配置）。实验窗口有此样式；无此样式时合成树叠在 GDI 重定向表面之上，预期可用但未实测，Task 9 Step 8 验证。
- Task 9 是 wry fork 深度改造，长期需跟进上游。
- 多个步骤给出的是约束与判据而非完整代码，原因同 phase1-2：COM 胶水代码未编译验证就写死会产生不可验证的错误细节；任何一段连续 3 次编译失败即停下报告。
- Task 11 Step 1 的 `IDCompositionRectangleClip` 用法与 Task 10 Step 3 的 alpha 模式选择，实现时以实测为准。
- 触摸多一次 IPC 的延迟尚无实测，见 Task 13 Step 4。
