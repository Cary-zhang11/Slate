# DirectComposition 单层视频呈现设计

日期：2026-11-26
状态：设计待审阅（未实现）
关联：`docs/adr/0002-windows-media.md`（Decision 12）、`docs/adr/0004-windows-native-reopen-directcomposition.md`（本次重开决定）、`docs/superpowers/specs/2026-11-20-native-media-primary-webcodecs-fallback-design.md`（历史）

## 1. 背景与目标

当前原生投屏把 D3D11 画面放在 owned popup 顶层窗里，原因是 `WS_CHILD` 会被 WebView2 的 DirectComposition 盖住（Windows airspace）。副作用：跟随靠父窗子类化与手动 `SetWindowPos`，页面菜单、弹层会被视频窗盖住，Z 序、最小化、Alt-Tab 都要手工处理。

目标：视频与网页处于同一棵 DirectComposition 树，网页层在上且背景透明，页面弹层天然盖住视频，不再有独立视频窗口。

## 2. 范围

做：
- Windows：DirectComposition 合成呈现，popup 保留为回退。
- macOS：NSView/CAMetalLayer 叠放呈现，**只写代码，不验证**，标记 `UNVERIFIED`。
- 抽出 `VideoPresenter` 抽象。

不做：
- 不改业务逻辑，不动现有 Tauri 命令、控制通道、录屏、MCP。
- 不引入 WinUI 3 外壳（方案 2，另行评估）。
- 不把 macOS 代码宣称为已通过任何 Gate。

## 3. 与 ADR 0002 的关系

ADR 0002 Decision 12 规定 WebCodecs 为产品主线，原生路径为未通过 Gate 的实验备选，且重开原生实验须另立 Gate。本设计即该重开动作：
- 在合成路径通过本文第 10 节 Gate 之前，**WebCodecs 仍是默认主线**，本路径只能由环境变量显式开启。
- 已新增 ADR 0004（`docs/adr/0004-windows-native-reopen-directcomposition.md`）记录"重开原生路径"的决定，避免与 Decision 12 冲突。
- WebCodecs 的通过不得计为合成路径的通过。

## 4. 架构

```text
scrcpy 流 -> H.264 解码 -> VideoPresenter (trait)
                             |- PopupPresenter     现状，保留作回退
                             |- CompositionPresenter  Windows 新增
                             |- NsViewPresenter    macOS 新增（UNVERIFIED）
```

`VideoPresenter` 方法：`attach(host)`、`set_rect(rect_css, scale)`、`present(frame)`、`resize()`、`detach()`。业务代码只依赖该抽象。

渲染器选择有两层：

- **默认行为不变**：按 ADR 0002 Decision 12，默认仍走 WebCodecs，本设计的合成路径不自动生效。
- **显式开启原生时**（`DEVICE_CONSOLE_RENDERER` 指定，或 Gate 通过后改为默认）：合成 -> popup -> WebCodecs 逐级回退。

每级失败都写入 `fallback_reason` 并在状态栏显示当前渲染器。

## 5. Windows 实现

合成树（宿主在 Tauri 主窗 HWND 上创建）：

```text
IDCompositionDevice -> Target(HWND) -> 根 visual
   |- visual[0] 视频：D3D11 交换链（CreateSwapChainForComposition）
   `- visual[1] 网页：WebView2 合成控制器（背景透明）
```

- WebView2 改用 `CreateCoreWebView2CompositionControllerWithOptions`，通过 `SetRootVisualTarget` 挂到 visual[1]。接口已在 `webview2-com-sys 0.39.1` 中确认存在（`SetRootVisualTarget`、`SendMouseInput`、`SendPointerInput`）。
- 视频渲染复用现有 `D3d11Presenter` 的 NV12 着色器与渲染逻辑，仅把交换链创建方式从 `CreateSwapChainForHwnd` 换成 `CreateSwapChainForComposition`，并 `SetContent` 到 visual[0]。
- 窗口已是 `decorations: false`（自绘标题栏），无需处理原生非客户区与网页的拼合。

### wry 补丁

wry 0.57.3 无任何合成模式引用，只调用 `CreateCoreWebView2Controller(hwnd)`。改动范围收敛为 wry 的 `create_controller()`（`src/webview2/mod.rs`）新增合成分支，经 `[patch.crates-io]` 指向 fork。`tauri-runtime-wry` 只调用 `WebViewBuilder`，预计无需 fork，**实现第一步须再确认**。

HWND 模式创建的 controller 无法转换为合成模式，故必须在创建入口分叉；`Webview::with_webview` 无法事后补救。

## 6. 坐标语义（DPI）

前端改为上报 **CSS 像素**（不再乘 `devicePixelRatio`），由合成层按显示器 DPI 自行换算为 DIP。理由：DirectComposition visual 使用 DIP，随显示器缩放自动处理，混合 DPI 多屏天然正确。

影响：
- `MirrorPanel.tsx` 中 `dprScale`（约第 56 行）及其两处调用（约第 169-174、488-495 行）改为直接传 CSS 像素。
- popup 回退路径在 Rust 侧自行乘以 DPI，换算只存在于回退分支。
- 上报接口同时携带当前 `devicePixelRatio`，供 Rust 侧在回退时使用。

## 7. 输入分流

合成模式下 WebView2 没有自己的 HWND，所有鼠标键盘消息先到宿主窗口。

机制：宿主**不做几何分流**，一律转交 WebView2（`SendMouseInput`、`SendPointerInput`、键盘事件）。视频区域在 DOM 中是一个透明元素，由其指针事件处理器换算为设备坐标，再走现有注入命令，即复用 WebCodecs 路径的输入代码。页面上盖在视频上的菜单与弹层，由浏览器自己的命中测试拦截事件，无需额外处理。

注意：这是**复用 DOM 路径，不是复用覆盖层的窗口过程**。现有覆盖层的 `surface_proc` / `surface_mouse`（`video_surface.rs:214-265`，提交 a6470e3 引入）在合成路径下不再使用，仅 popup 回退路径保留。两者差异：
- 事件入口：Win32 窗口消息 vs DOM 指针事件。
- 坐标基准：覆盖层自己 `GetClientRect` + lparam，单层比例（`surface_send_touch`，第 271-300 行）；DOM 路径用 `mapViewportPoint`（`MirrorPanel.tsx:280-296`）。

### 与现有原生的输入开销对比

现有原生覆盖**只处理鼠标三键**（左键触摸、右键返回、中键主页）。滚轮与键盘不走它，走前端 DOM 路径，本来就有 IPC。逐项看：

| 输入 | 现有原生 | 本方案 | 变化 |
|---|---|---|---|
| 触摸 | 零 IPC（窗口过程 -> Rust） | 一次 IPC（DOM -> invoke -> Rust） | 退步 |
| 滚轮 | 一次 IPC（DOM） | 一次 IPC（DOM） | 持平 |
| 键盘 | 一次 IPC（DOM） | 一次 IPC（DOM） | 持平 |

**触摸是唯一退步项。** 视频链路（收包、硬解、呈现）两者完全一致，不受影响，这是本方案要守住的部分。

### 取舍与依据

当前 scrcpy 连接本来就是两条独立 socket：视频 socket 与控制 socket（`video=true`、`control=true`，`audio=false`），不存在音视频同步问题。控制消息 fire-and-forget，设备立即处理；视频经采集、编码、传输、解码、呈现，固有延迟为几十毫秒。

触摸多出的 IPC 开销相对该固有延迟的量级**尚未实测**，第 9 节第 2 步须测量后再判定是否可接受，不预先断言占比小。

已评估的备选：
- 宿主按几何分流，视频区直发触摸（零 IPC）：盖在视频上的弹层点不到，必然复现，否决。
- 宿主分流 + DOM 上报遮挡矩形：可行，但遮挡矩形与 CSS 动画、过渡、滚动裁剪难以保持同步，一旦不同步会"点穿"，复杂度显著高于收益，暂不做。
- 宿主分流 + 单一布尔开关（弹层打开时前端通知宿主"网页接管输入"）：复杂度低于矩形方案，且能保住零 IPC。作为触摸延迟实测不达标时的首选替代，本设计不实施。

决定：采用"全部交 WebView2"。若第 2 步实测证明触摸延迟不可接受，改采布尔开关方案。

### 手势映射须保持等价

合成路径须与现有原生覆盖的手势完全等价，否则是一次静默的行为变更：

| 手势 | 设备动作 | 现有原生 | DOM 路径现状 | 处置 |
|---|---|---|---|---|
| 左键拖动 | 触摸 DOWN/MOVE/UP | 已有（`surface_mouse`） | 已有（`onPointerDown/Move/Up`） | 直接复用 |
| 右键 | KEYCODE_BACK(4) | 已有（第 261 行） | 已有（`onContextMenu`，`MirrorPanel.tsx:636-640`） | 直接复用 |
| 中键 | KEYCODE_HOME(3) | 已有（第 262 行） | **缺失**（无 `onAuxClick`） | **须补 `onAuxClick` -> `tapKey(3)`** |
| 滚轮 | scroll | 不处理 | 已有（`onWheel`） | 直接复用 |

中键=主页已确认为在用操作，故 DOM 路径必须补 `onAuxClick` 映射，不得作为行为变更放弃。该条列入第 10 节 Gate。

**真正的风险是坐标一致性，而非 IPC 延迟**：点击位置与设备响应位置若对不上，用户会误认为"不同步"。第 6 节改变了坐标语义，须由第 10 节第 4、8 条验证。

IME 的组字窗口位置、光标形状需宿主单独处理，是风险最高的一块（见第 11 节）。

## 8. macOS 实现（UNVERIFIED）

- WKWebView 无 airspace 问题。在窗口 `contentView` 中，`CAMetalLayer` 视频视图置于 WKWebView 之下，WKWebView 背景设为透明。
- 解码需新写：现有 `h264_decoder.rs` 基于 Windows Media Foundation，macOS 使用 VideoToolbox，这是 macOS 侧最大代码量。
- WKWebView 透明需 Tauri 的 `macOSPrivateApi`，会影响 App Store 上架；当前面向本地分发，影响有限，但须记录。
- 全部代码用 `cfg(target_os = "macos")` 隔离，不影响 Windows 构建。
- 本阶段只保证能编译、代码路径完整，不执行任何验证，状态一律标 `UNVERIFIED`。

## 9. 分步与止损

1. 抽出 `VideoPresenter`，把 popup 放进去（零行为变化，用现有测试验证无回归）。
2. 确认 `tauri-runtime-wry` 是否需改；fork wry，在**空白页**验证"透明 WebView2 盖在交换链上，能点、能输入"。同一步内测量触摸端到端延迟（DOM 指针事件到控制 socket 发出），作为第 7 节取舍的判定依据。
3. 接入真实视频。
4. 输入转发、IME、UIA、DPI。
5. macOS 代码（并行，不阻塞）。

**止损点在第 2 步**：若中文输入在合成模式下无法解决，停止本方案，转向 WinUI 3 方案。第 1 步的抽象对两条路线都有价值。

## 10. Windows Gate

1. 中文输入法：组字、候选框位置、上屏。
2. 页面弹层盖住视频。
3. 拖动、缩放窗口时视频不滞后。
4. 100/125/150/200% DPI 与混合 DPI 多屏，坐标一致。
5. UIA 树可读，现有端到端脚本仍可运行。
6. 回退链：人为令合成失败，确认落到 popup，且 `fallback_reason` 正确。
7. 触摸、按键、文本注入在合成路径下仍可用，失焦释放与断连清理不变。
8. 坐标一致性（独立于第 4 条，须单独验证）：在每种 DPI 与缩放档位下，于视频画面四角及中心点击，设备端落点与视觉位置一致；旋转、zoom 变化、窗口跨屏拖动后重复。此项失败即为阻断项——用户会将其感知为"点击不同步"。
9. 手势等价（第 7 节表）：左键拖动、右键返回、中键主页、滚轮四项，合成路径与现有原生覆盖行为一致。中键须先补 `onAuxClick`。

macOS 仅列同类项，不执行。

## 11. 风险

- IME 与合成控制器的配合最不确定，决定本方案成败。
- 坐标一致性：第 6 节改变上报语义后，缩放、旋转、跨屏、zoom 组合下易出现落点偏差，且用户会误判为"延迟/不同步"。
- wry fork 需长期跟进上游。
- UIA 需在宿主侧桥接，现有 UIA 脚本可能受影响。
- 触摸是唯一相对现有原生退步的输入项（多一次 IPC），延迟尚无实测；不达标则改采布尔开关方案（见第 7 节）。
- macOS 代码无验证，可能存在大量运行期问题。
