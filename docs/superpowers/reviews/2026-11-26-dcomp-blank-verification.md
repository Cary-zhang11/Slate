# DirectComposition 合成模式 — 阶段 1~2 验证记录

日期：2026-11-26
关联：`docs/adr/0004-windows-native-reopen-directcomposition.md`、`docs/superpowers/plans/2026-11-26-directcomposition-phase1-2.md`

## 状态

**PARTIAL / 待人工验证。** 代码全部写完并编译通过，自动测试大部分通过；止损裁决所需的 8 项人工验证清单尚未执行，暂不能裁决继续或停止。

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

## 阻断（环境）

| 项 | 现象 | 判断 |
|---|---|---|
| 主应用测试运行 | `cargo test -p device-console-app` 报 `0xc0000139 STATUS_ENTRYPOINT_NOT_FOUND`，测试二进制启动即失败 | 进程 `device-console-app.exe`（PID 53908）占用 `target\debug\device-console-app.exe`，且测试二进制链接的 DLL 入口点不匹配。阶段 1 的改动是纯 Rust 类型重构（presenter 槽位 `D3d11Presenter` → `Box<dyn VideoPresenter>`），不引入任何新 DLL 依赖，**不可能是该错误的成因**。改动前基线 worktree 因 proc macro 环境差异无法直接对比。需在关闭占用进程后重测确认。 |

## 未完成（需人工，无法代做）

止损点裁决依赖以下 8 项，须在真实机器上运行 `experiments/dcomp-blank/target/debug/dcomp-blank.exe` 逐项确认：

| # | 验证项 | 通过判据 | 结果 |
|---|---|---|---|
| 1 | 洋红视频可见 | 窗口下半部分透出洋红 | 待测 |
| 2 | 网页盖在视频上 | 白色面板遮住洋红 | 待测 |
| 3 | 点击按钮 | 点后窗口标题变为 `clicked ...` | 待测 |
| 4 | 英文输入 | `<input>` 可键入 ASCII | 待测 |
| 5 | 中文输入：组字 | 微软拼音输入 `nihao` 出现组字下划线 | 待测 |
| 6 | 中文输入：候选框位置 | 候选窗出现在输入框附近 | 待测 |
| 7 | 中文输入：上屏 | 选词后"你好"进入输入框，`log` 显示 `compositionend` | 待测 |
| 8 | 窗口拖动/缩放 | 视频与网页同步，无错位 | 待测 |

触摸延迟测量（宿主 `WM_LBUTTONDOWN` → DOM `pointerdown`）同样需人工运行后记录。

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
