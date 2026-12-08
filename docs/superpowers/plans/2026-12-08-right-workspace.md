# 右侧工作区实施方案

> **For agentic workers:** Work through the tasks in order. Keep media, Inspector, and MCP regression tests independent.

**Goal:** 五个右侧 Tab 反馈及时、不会串设备；精简右栏的原图和录制操作准确、可恢复。

**Architecture:** 继续使用现有 React/Tauri 面板与投屏会话，只追加 UI 状态，不改变视频或输入传输。应用、日志、快照等异步结果核对请求目标，MCP 审批沿用现有授权判定。

**Tech Stack:** React / TypeScript、Tauri / Rust、Node validation fixtures。

---

- [x] 媒体操作：在 `compact-video-only.test.mjs` 覆盖部分成功、复制重试、截图与录制并行和焦点恢复。截图结果独立于录制结果，折叠右栏也能看到快捷键反馈。录制锁定原设备，没有可靠开录信号时只显示忙态。
- [x] 设置与设备：由 `MirrorPanel.tsx` 传出当前会话状态，`App.tsx` 按设备传给 `Inspector.tsx`；后端加载的会话画质不与下次保存值混用。恢复布局不恢复设备。默认收起诊断，不因隐藏的诊断采样触发 React 渲染。
- [x] 应用与日志：本地搜索，按设备隔离结果，日志只手动拉取；增加延迟返回、窄栏和刷新失败保留旧列表的回归。
- [x] MCP：角标改用事件；脱敏卡片可区分是否针对当前设备，审批 ID 不再复用；只读自检有截止时间，不触发截图文件、剪贴板或 Agent 活动。风险判定和 Agent 批准后重试的方式不变。
- [x] 自动验证：`npm test`（387 通过）、`cargo test --locked --offline -j 1`（297 通过、4 跳过）、新版 MCP Bridge 的本机模拟 IPC 回归（8 通过），以及 Windows `npm run tauri -- build --no-bundle`。
- [ ] 真机验收：30 次切换和焦点恢复、125%/150% 实际显示缩放、反馈和操作延迟 p95、钉钉自动框选及原图粘贴。浏览器模拟不替代这些实测。
