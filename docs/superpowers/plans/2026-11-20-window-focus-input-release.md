# Window Focus Input Release Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 当 Tauri 主窗失焦或页面隐藏时，补发所有活跃 touch/key 的 `UP` 消息，同时保持 scrcpy 视频流和 WebCodecs 解码器继续运行。

**Architecture:** Rust 侧复用现有 `release_messages()` / `release_control_inputs()`，把释放逻辑改成返回生成消息数，并暴露一个 Tauri command。前端在 `MirrorPanel` 中监听 `blur` 与 `visibilitychange hidden`，仅调用该命令释放输入，不停止视频。

**Tech Stack:** Rust、Tauri commands、React、TypeScript、Node test runner。

---

### Task 1: Rust 释放计数与 Tauri 命令

**Files:**
- Modify: `apps/desktop/src-tauri/src/video_surface.rs:216-224`
- Modify: `apps/desktop/src-tauri/src/video_surface.rs:860-891`
- Modify: `apps/desktop/src-tauri/src/lib.rs:167-173`

- [ ] **Step 1: Write the failing test**

在 `apps/desktop/src-tauri/src/video_surface.rs` 的 `mod tests` 中，`release_messages_are_empty_when_no_active_input` 之后加入：

```rust
    #[test]
    fn release_control_inputs_returns_generated_message_count() {
        let control = Arc::new(Mutex::new(None));
        let touches = Arc::new(Mutex::new(HashSet::from([7i64])));
        let keys = Arc::new(Mutex::new(HashSet::from([4i32])));

        let count = release_control_inputs(&control, &touches, &keys);

        assert_eq!(count, 2);
        assert!(touches.lock().unwrap().is_empty());
        assert!(keys.lock().unwrap().is_empty());
    }
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p device-console-app video_surface::tests::release_control_inputs_returns_generated_message_count`

Expected: FAIL，编译类型错误，因为当前 `release_control_inputs()` 返回 `()`，不能和 `2` 做 `assert_eq!`。

- [ ] **Step 3: Write minimal implementation**

把 `apps/desktop/src-tauri/src/video_surface.rs` 中的 `release_control_inputs()` 替换为：

```rust
fn release_control_inputs(
    control: &Arc<Mutex<Option<TcpStream>>>,
    active_touches: &Arc<Mutex<HashSet<i64>>>,
    active_keys: &Arc<Mutex<HashSet<i32>>>,
) -> usize {
    let messages = release_messages(active_touches, active_keys);
    let count = messages.len();
    for message in messages {
        let _ = send_control_bytes(control, &message);
    }
    count
}
```

`stop_stream()` 和 stream cleanup 现有调用不需要修改，返回值会被自动忽略。

- [ ] **Step 4: Add Tauri command**

在 `device_console_native_text()` 之后加入：

```rust
#[tauri::command]
pub fn device_console_native_release_inputs(
    state: tauri::State<'_, NativeSurfaceState>,
) -> Result<usize, String> {
    Ok(release_control_inputs(
        &state.control,
        &state.active_touches,
        &state.active_keys,
    ))
}
```

- [ ] **Step 5: Register the command**

在 `apps/desktop/src-tauri/src/lib.rs` 的 `invoke_handler!` 中，把末尾的：

```rust
            #[cfg(target_os = "windows")]
            video_surface::device_console_native_text
```

替换为：

```rust
            #[cfg(target_os = "windows")]
            video_surface::device_console_native_text,
            #[cfg(target_os = "windows")]
            video_surface::device_console_native_release_inputs
```

- [ ] **Step 6: Run tests and verify they pass**

Run: `cargo test -p device-console-app video_surface::tests::release_control_inputs_returns_generated_message_count`

Expected: PASS，1 test passed。

Run: `cargo test --workspace`

Expected: PASS，所有 Rust 测试通过。

Run: `cargo check --workspace`

Expected: PASS。

- [ ] **Step 7: Commit**

```bash
git add apps/desktop/src-tauri/src/video_surface.rs apps/desktop/src-tauri/src/lib.rs
git commit -m "feat: 增加失焦输入释放命令"
```

---

### Task 2: 前端失焦与页面隐藏监听

**Files:**
- Modify: `apps/desktop/src/hooks/useMedia.ts:111-118`
- Modify: `apps/desktop/src/features/mirror/MirrorPanel.tsx:9-18`
- Modify: `apps/desktop/src/features/mirror/MirrorPanel.tsx:132-142`

- [ ] **Step 1: Add frontend command wrapper**

在 `apps/desktop/src/hooks/useMedia.ts` 的 `nativeText()` 之后加入：

```ts
export async function nativeReleaseInputs(): Promise<number> {
  try {
    const value = await invoke<number>("device_console_native_release_inputs");
    return typeof value === "number" ? value : 0;
  } catch {
    return 0;
  }
}
```

- [ ] **Step 2: Import the wrapper**

在 `apps/desktop/src/features/mirror/MirrorPanel.tsx` 的 `useMedia` import 中，把：

```ts
  nativeKey,
  nativeText,
```

替换为：

```ts
  nativeKey,
  nativeReleaseInputs,
  nativeText,
```

- [ ] **Step 3: Add blur and visibility listeners**

在现有 F9 `useEffect` 之后、现有 `useEffect(() => () => detachVideoRef.current?.(), []);` 之前加入：

```tsx
  useEffect(() => {
    const releaseInputs = () => {
      if (!embedded) return;
      void nativeReleaseInputs().then((count) => {
        if (count > 0) feedback("输入已释放 · 视频继续");
      });
    };
    const onVisibilityChange = () => {
      if (document.hidden) releaseInputs();
    };
    window.addEventListener("blur", releaseInputs);
    document.addEventListener("visibilitychange", onVisibilityChange);
    return () => {
      window.removeEventListener("blur", releaseInputs);
      document.removeEventListener("visibilitychange", onVisibilityChange);
    };
  }, [embedded]);
```

该 effect 依赖 `[embedded]`，确保监听器读取当前状态；状态变化或卸载时移除旧监听。

- [ ] **Step 4: Run frontend checks**

Run: `Set-Location 'D:/Slate/apps/desktop'; npm run build`

Expected: PASS。

Run from repository root: `npm test`

Expected: PASS，324/324 tests passed。

- [ ] **Step 5: Commit**

```bash
git add apps/desktop/src/hooks/useMedia.ts apps/desktop/src/features/mirror/MirrorPanel.tsx
git commit -m "feat: 主窗失焦时释放设备输入"
```

---

### Task 3: 证据清单记录实现状态

**Files:**
- Modify: `evidence/manifests/scrcpy-v5-control-channel-2026-11-20.json:74-105`

- [ ] **Step 1: Add focus release implementation entry**

在 `liveTextProbe` 对象之后、`statusReporting` 之前加入：

```json
  "focusRelease": {
    "status": "implemented-not-live-verified",
    "command": "device_console_native_release_inputs",
    "triggers": [
      "window blur",
      "document visibilitychange hidden"
    ],
    "behavior": "drains active touches and keys, sends UP messages, and keeps the video stream running"
  },
```

- [ ] **Step 2: Record implementation in verified and keep live verification pending**

在 `verified` 数组中，`"Frontend build compiles with pointer, navigation and text input panel wiring",` 之后加入：

```json
    "Focus-loss release command and generated-message count unit test are implemented",
```

保持 `notVerified` 中的 `"Input release on focus loss or stream disconnect"` 不变。

把 `conclusion` 替换为：

```json
  "conclusion": "scrcpy v5.0.1 control socket, key injection and touch injection are live-verified; text/IME and focus-loss release remain pending device validation. Focus-loss release implementation is present but not live-verified."
```

- [ ] **Step 3: Validate manifest and commit**

Run:

```powershell
$manifest = Get-Content -Raw 'D:/Slate/evidence/manifests/scrcpy-v5-control-channel-2026-11-20.json' | ConvertFrom-Json; if ($manifest.focusRelease.status -ne 'implemented-not-live-verified') { throw 'unexpected focus release status' }; 'manifest-json-ok'
```

Expected: `manifest-json-ok`。

```bash
git add evidence/manifests/scrcpy-v5-control-channel-2026-11-20.json
git commit -m "docs: 记录失焦释放实现状态"
```
