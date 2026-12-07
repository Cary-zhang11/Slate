# 右侧投屏画质 Implementation Plan

> **For agentic workers:** Use test-driven development and the checkpoints below.

**Goal:** 不通过后台命令即可配置投屏画质，保留当前投屏及默认值。

**Architecture:** Tauri 负责读写、校验和选择偏好；编码器在启动时获取配置快照。Inspector 添加独立表单。

**Tech Stack:** React / TypeScript / Tauri / Rust。

- [x] 新增 `tests/validation/mirror-video-settings.test.mjs`，挂载真实 Inspector，验证离线加载、保存、失败提示、重新打开时显示持久值、不启停现有流；先确认缺少表单导致失败。
- [x] 新建 `apps/desktop/src-tauri/src/video_profile.rs`，测试默认、环境变量回退、真实临时文件读写替换、无效输入保留原文件。在 `lib.rs` 注册读写命令，在 `video_surface.rs` 绑定会话快照，在 `mcp_ipc.rs` 保持字段兼容并优先报告会话参数。
- [x] 新建 `apps/desktop/src/features/inspector/MirrorVideoSettings.tsx`，在 Inspector 现有投屏模式区域后放置表单，并复用侧栏样式。
- [x] 跑浏览器回归、Rust workspace 和前端构建；复核配置不会触发重连。浏览器及契约等测试 375 项，Rust 285 项通过（4 项默认忽略）；Windows Tauri release 构建成功。未接管正在运行的应用做实机切档。
