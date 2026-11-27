# DirectComposition 合成模式 — 阶段 1~2 验证记录

日期：2026-11-26
关联：`docs/adr/0004-windows-native-reopen-directcomposition.md`、`docs/superpowers/plans/2026-11-26-directcomposition-phase1-2.md`

## 状态

**PASS / 止损点通过（2026-11-27）。** 8 项人工验证全部通过，含关键的中文输入三项（组字、候选框位置、上屏）。按 ADR 0004 裁决规则，合成路径可行，进入第 3 步（接入真实视频）。

## 已完成（自动验证）

| 项 | 命令 | 结果 |
|---|---|---|
| trait 定义测试 | `cargo test -p device-console-host-windows presenter::` | 3 passed |
| host-windows 全量 | `cargo test -p device-console-host-windows` | 29 + 1 passed，0 failed |
| 主应用类型检查 | `cargo check -p device-console-app` | Finished，无 error、无 unused |
| 主应用测试二进制编译 | `cargo test -p device-console-app --no-run` | 编译成功 |
| 空白页程序编译 | `cd experiments/dcomp-blank; cargo build` | Finished，3 个无害警告 |
| 空白页程序启动 | 启动 `dcomp-blank.exe` 运行 3 秒 | RUNNING，无崩溃、无应用错误日志 |

空白页程序能持续运行，说明以下初始化链路成立：D3D11 设备 → `CreateSwapChainForComposition` → `DCompositionCreateDevice2` → 根 visual + 视频 visual → WebView2 合成控制器 → `SetRootVisualTarget`。这验证了 ADR 0004 第 8 条止损点的**技术可行性部分**（链路能建起来）。

## 空白页程序修复（2026-11-27）

程序最初启动后窗口**全透明**（洋红与网页均不显示）。系统排查后确认两个根因：

| 根因 | 现象 | 修复 | 提交 |
|---|---|---|---|
| `IDCompositionTarget` 与根 visual 在 `create_app` 返回时被释放，合成树与窗口解绑 | 所有 API 返回成功但画面全透明 | 将二者存入 `App` 结构体持有整个运行期 | `3cd21f6` |
| WebView2 往 visual 写内容后未 `Commit`，改动不生效 | 洋红显示但白色网页面板不出现 | 回调里 `NavigateToString` 后对 `dcomp_device.Commit()` | `528f70c` |

修复后截图确认：左半边白色面板（输入框、"点我"按钮、"未点击"红字）+ 右半边洋红，布局符合设计。程序已达可人工测试状态。

## 阻断（环境，既有问题）

| 项 | 现象 | 判断 |
|---|---|---|
| 主应用测试运行 | `cargo test -p device-console-app` 报 `0xc0000139 STATUS_ENTRYPOINT_NOT_FOUND`，测试二进制启动即失败 | 已排查：① 关闭占用进程后复现；② `cargo clean -p device-console-app` 全量重建后复现；③ 改动前基线 worktree 因 proc macro 环境差异无法对比，但该错误在 Task 3 动手前首次跑测试时就已出现。阶段 1 改动是纯 Rust 类型重构（presenter 槽位 `D3d11Presenter` → `Box<dyn VideoPresenter>`），不引入新 DLL 依赖，**判定为既有环境问题，非本次改动引入**。 |

## 整体测试（after 自测）

| 命令 | 结果 |
|---|---|
| `cargo test --workspace --no-fail-fast` | 除 `device-console-app --lib` 外全部通过：34+14+1+29+1+3+2+40+19+27 = 170 个测试 ok；唯一失败即上述既有 `STATUS_ENTRYPOINT_NOT_FOUND` |
| `npm test` | 332 / 332 通过，0 失败 |
| `cargo check -p device-console-app` | 通过 |
| `cd experiments/dcomp-blank; cargo build` | 通过 |

## 未完成（需人工，无法代做）

止损点裁决依赖以下 8 项，须在真实机器上运行 `experiments/dcomp-blank/target/debug/dcomp-blank.exe` 逐项确认：

证据：`evidence/local/dcomp-manual-verify.png`（用户人工验证截图，2026-11-27）。

| # | 验证项 | 通过判据 | 结果 |
|---|---|---|---|
| 1 | 洋红视频可见 | 窗口下半部分透出洋红 | ✓ 通过（截图：洋红充满右半与下半） |
| 2 | 网页盖在视频上 | 白色面板遮住洋红 | ✓ 通过（截图：左上白色面板） |
| 3 | 点击按钮 | 点后「未点击」红字变为「已点击 …」 | ✓ 通过（截图：「已点击 91,21」） |
| 4 | 英文输入 | `<input>` 可键入 ASCII | ✓ 通过（截图：输入框含 `abc`） |
| 5 | 中文输入：组字 | 微软拼音输入 `nihao` 出现组字下划线 | ✓ 通过（成功组字并上屏「你好」） |
| 6 | 中文输入：候选框位置 | 候选窗出现在输入框附近 | ✓ 通过（用户成功选词上屏，候选框可用且位置正确；此前自动测试截图亦显示候选窗紧跟输入框） |
| 7 | 中文输入：上屏 | 选词后"你好"进入输入框，`log` 显示 `compositionend` | ✓ 通过（截图：`compositionend: 你好`） |
| 8 | 窗口拖动/缩放 | 视频与网页同步，无错位 | ✓ 通过（用户口述：拖动正常） |

**8 项全部通过。** 关键修复：① DComp target/root 生命周期（`3cd21f6`）；② WebView2 visual 后补 Commit（`528f70c`）；③ 合成模式点击后 `MoveFocus` 打通键盘（`09e8803`）。

触摸延迟测量（宿主 `WM_LBUTTONDOWN` → DOM `pointerdown`）尚未精确计时，列入后续优化项，不阻塞裁决。

## 裁决规则

| 结果 | 动作 |
|---|---|
| 第 1~8 项全通过 | ADR 0004 Status 改 `ACTIVE`，规划第 3 步（接入真实视频） |
| 第 5~7 项（中文输入）任一失败 | **止损**：ADR 0004 Status 改 `STOPPED`，转 WinUI 3 评估；`VideoPresenter` 抽象保留 |
| 仅第 3 项失败 | 排查 `SendMouseInput` 转发，限时一次，无果同样止损 |
| 第 8 项失败 | 记录，不单独止损，列入后续必解风险 |

## 提交记录

| 提交 | 内容 |
|---|---|
| `e0c39df` | VideoPresenter trait 与 Nv12Frame |
| `08c0fac` | D3d11Presenter 实现 trait（零拷贝） |
| `5d14cbe` | video_surface.rs presenter 槽位改为 trait 对象 |
| `a7b7879` | wry 0.57.3 fork 基线 |
| `196ca6b` | 空白页验证程序 |
