# 窗口失焦输入释放设计

日期：2026-11-20  
状态：用户已批准方案 A；本文进入用户复核阶段。本文不代表实现完成或真机验证通过。

## 1. 背景

当前真机控制链路在 `NativeSurfaceState` 中维护 `active_touches` 和 `active_keys`。`stop_stream()` 与视频流 cleanup 会调用 `release_control_inputs()`，补发所有活跃触点和按键的 `UP` 消息。

但窗口失焦时，前端 canvas 可能收不到 `pointerup` / `pointercancel`，键盘按钮也可能来不及补发 `UP`。如果此时只保持视频流，设备可能停留在按下状态。需要在不失焦中断预览的前提下，主动释放输入。

## 2. 目标

- Tauri 主窗失焦或页面隐藏时，补发所有活跃 touch/key 的 `UP`。
- 保持 scrcpy 视频流和 WebCodecs decoder 不停止、不 detach。
- 返回本次生成的释放消息数量，供 UI 反馈和后续证据记录。
- 保持现有 stop/disconnect cleanup 行为不变。

## 3. 非目标

- 不在失焦时调用 `stopNativeScrcpy()`。
- 不实现焦点恢复后的输入会话自动重建。
- 不修改文本 / IME 注入路径。
- 不把“生成并写出释放消息”当作设备端已确认释放；真机验证仍保持 pending。

## 4. 架构与组件

### 4.1 Rust 侧

文件：`apps/desktop/src-tauri/src/video_surface.rs`

- 将 `release_control_inputs()` 调整为返回 `usize`，表示本次生成的释放消息条数。
- 实现保持单次 drain：
  1. 调用 `release_messages()` 从 `active_touches` / `active_keys` 取出并清空状态；
  2. 用 `messages.len()` 得到计数；
  3. 逐条调用 `send_control_bytes()`；
  4. 返回计数。
- 新增 Tauri command：
  - 名称：`device_console_native_release_inputs`
  - 签名：`state: tauri::State<'_, NativeSurfaceState> -> Result<usize, String>`
  - 行为：调用计数版释放逻辑，不主动返回错误；控制 socket 未连接或发送失败时仍返回已生成消息数。
- `stop_stream()` 和 cleanup 继续调用释放逻辑，忽略返回值。

文件：`apps/desktop/src-tauri/src/lib.rs`

- 注册 `video_surface::device_console_native_release_inputs`。

### 4.2 前端侧

文件：`apps/desktop/src/hooks/useMedia.ts`

- 新增 `nativeReleaseInputs(): Promise<number>`，调用 `device_console_native_release_inputs`。

文件：`apps/desktop/src/features/mirror/MirrorPanel.tsx`

- 在 `useEffect` 中注册：
  - `window` 的 `blur` 事件；
  - `document` 的 `visibilitychange` 事件，仅在 `document.hidden === true` 时触发。
- 处理函数：
  - 仅当 `embedded === true` 时执行；
  - 调用 `nativeReleaseInputs()`；
  - 返回计数大于 0 时显示 `输入已释放 · 视频继续`；
  - 不停止视频流，不调用 `detachVideoRef.current?.()`。
- 该 `useEffect` 的依赖数组为 `[embedded]`，确保监听器读取当前状态；状态变化或组件卸载时移除旧监听，避免闭包拿到旧的 `embedded` 值。

## 5. 数据流

```text
window blur / document hidden
  -> nativeReleaseInputs()
  -> drain active_touches / active_keys
  -> 构造 touch UP / key UP 消息
  -> 写入 scrcpy control socket
  -> 返回生成消息数
  -> UI 可选反馈
```

## 6. 错误处理与边界

- 控制 socket 为 `None`：仍清空活跃输入集合并返回生成的释放消息数；不向 UI 抛错。
- 单条消息写入失败：沿用现有 cleanup 行为，忽略该条发送结果；计数表示“已生成消息”，不声明设备端确认。
- 状态锁失败：返回 `0`，不中断 UI。
- 重复触发：第一次调用后活跃集合被清空，后续调用返回 `0`，操作幂等。
- `embedded === false` 时前端不调用命令，避免停止状态下产生无意义反馈。

## 7. 测试策略

- 扩展 `video_surface.rs` 单测：
  - 活跃 touch/key 被 drain 后，计数等于生成的 `UP` 消息数；
  - drain 后再次释放返回 `0`。
- 保留并运行现有：
  - `cargo test --workspace`
  - `cargo check --workspace`
  - `npm test`
  - `npm run build`
- 真机验证不作为本设计的代码合并条件；后续需要单独记录一次失焦释放证据。

## 8. 验收标准

- 主窗失焦后，所有活跃 touch/key 都会生成并写出 `UP`。
- 视频流继续显示，WebCodecs 解码器不被销毁。
- 重复失焦不会重复发送释放消息。
- 现有 stop/disconnect cleanup 行为不变。
- 单测、构建与全量测试通过。
- 证据清单明确标记真机失焦释放为 pending，直到取得实际设备证据。
