# 原生媒体主线实现计划（已归档 / 非当前方向）

> **状态：已被 2026-11-23 决策冻结，不再执行。** 用户 2026-11-23 决定改用 WebCodecs Canvas 为默认/产品主线，原生 D3D11/HWND 降级为未通过 Gate 的实验备选。本计划的任务 1–4 代码已实现但被还原为实验开关，Task 5（原生主线 Gate 证据）不再作为产品前置条件。当前方向见 roadmap 阶段 01W 与 `docs/adr/0002-windows-media.md` Decision 12。以下内容仅作历史记录。

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 将宿主原生 decode/render 恢复为 Slate 的媒体主线，同时保留 WebCodecs Canvas fallback；原生路径必须由 Rust host 拥有解码和呈现面，不重父级 scrcpy/SDL 顶层窗口，不走 GDI 白色回读路径。

**Architecture:** scrcpy v5.0.1 仍负责 H.264 与控制 socket。Rust host 解析 packet，用 `H264Decoder` 解码为 NV12/BGRA，并通过 D3D11 swap chain 在 Tauri 主窗的子 HWND 上呈现。WebCodecs 路径保留，但只在 fallback 模式接收 `native-scrcpy-packet` 事件。

**Tech Stack:** Rust、Tauri commands、Media Foundation H.264 MFT、D3D11/DXGI、React/TypeScript。

---

### Task 1: 加入 renderer mode 状态与命令

**Files:**
- Modify: `apps/desktop/src-tauri/src/video_surface.rs`
- Modify: `apps/desktop/src-tauri/src/lib.rs`
- Modify: `apps/desktop/src/hooks/useMedia.ts`
- Modify: `apps/desktop/src/consoleState.ts`

- [ ] **Step 1: 写失败测试**

在 `video_surface.rs` 的 `mod tests` 加入：

```rust
    #[test]
    fn renderer_mode_from_env_defaults_to_native() {
        assert_eq!(renderer_mode_from_env(None), RendererMode::NativePrimary);
        assert_eq!(
            renderer_mode_from_env(Some("webcodecs".to_string())),
            RendererMode::WebCodecsFallback
        );
        assert_eq!(
            renderer_mode_from_env(Some("native".to_string())),
            RendererMode::NativePrimary
        );
    }
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test -p device-console-app renderer_mode_from_env_defaults_to_native`

Expected: FAIL，`RendererMode` 与 `renderer_mode_from_env` 不存在。

- [ ] **Step 3: 实现 mode 类型和解析**

在 `video_surface.rs` 顶部加入：

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RendererMode {
    NativePrimary,
    WebCodecsFallback,
}

fn renderer_mode_from_env(value: Option<String>) -> RendererMode {
    match value.as_deref() {
        Some("webcodecs") | Some("webcodecs-fallback") => RendererMode::WebCodecsFallback,
        _ => RendererMode::NativePrimary,
    }
}
```

在 `NativeSurfaceState` 加字段：

```rust
    renderer_mode: Arc<Mutex<RendererMode>>,
    fallback_reason: Arc<Mutex<Option<String>>>,
```

新增命令：

```rust
#[tauri::command]
pub fn device_console_get_renderer_mode(
    state: tauri::State<'_, NativeSurfaceState>,
) -> Result<RendererMode, String> {
    state
        .renderer_mode
        .lock()
        .map(|guard| *guard)
        .map_err(|_| "renderer mode lock failed".to_string())
}

#[tauri::command]
pub fn device_console_set_renderer_mode(
    state: tauri::State<'_, NativeSurfaceState>,
    mode: RendererMode,
) -> Result<RendererMode, String> {
    let mut guard = state
        .renderer_mode
        .lock()
        .map_err(|_| "renderer mode lock failed".to_string())?;
    *guard = mode;
    Ok(mode)
}
```

为 `RendererMode` 增加 Deserialize：

```rust
use serde::Deserialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
```

- [ ] **Step 4: 注册命令**

在 `lib.rs` 的 `generate_handler!` 中加入：

```rust
            video_surface::device_console_get_renderer_mode,
            video_surface::device_console_set_renderer_mode,
```

- [ ] **Step 5: 前端封装**

在 `useMedia.ts` 加：

```ts
export type RendererMode = "nativePrimary" | "webCodecsFallback";

export async function getRendererMode(): Promise<RendererMode> {
  try {
    return await invoke<RendererMode>("device_console_get_renderer_mode");
  } catch {
    return "nativePrimary";
  }
}

export async function setRendererMode(mode: RendererMode): Promise<RendererMode> {
  try {
    return await invoke<RendererMode>("device_console_set_renderer_mode", { mode });
  } catch {
    return "nativePrimary";
  }
}
```

在 `consoleState.ts` 的 `ConsoleState` 加：

```ts
  rendererMode: RendererMode;
```

在 `initialState` 加：

```ts
  rendererMode: "nativePrimary",
```

- [ ] **Step 6: 验证并提交**

Run: `cargo test -p device-console-app renderer_mode_from_env_defaults_to_native`

Run: `cargo test --workspace`

Run: `cargo check --workspace`

Run: `Set-Location 'D:/Slate/apps/desktop'; npm run build`

```bash
git add apps/desktop/src-tauri/src/video_surface.rs apps/desktop/src-tauri/src/lib.rs apps/desktop/src/hooks/useMedia.ts apps/desktop/src/consoleState.ts
git commit -m "feat: 加入原生渲染模式状态"
```

---

### Task 2: 加入 D3D11 presenter

**Files:**
- Create: `crates/host-windows/src/d3d11_presenter.rs`
- Modify: `crates/host-windows/src/lib.rs`
- Modify: `crates/host-windows/Cargo.toml`

- [ ] **Step 1: 扩展 Windows crate features**

在 `crates/host-windows/Cargo.toml` 的 `windows` features 中加入：

```toml
"Win32_Graphics_Direct3D",
"Win32_Graphics_Direct3D11",
"Win32_Graphics_Dxgi",
"Win32_Graphics_Dxgi_Common",
```

- [ ] **Step 2: 实现 presenter 骨架**

新建 `d3d11_presenter.rs`，公开接口：

```rust
pub struct D3d11Presenter {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    swap_chain: IDXGISwapChain,
    width: u32,
    height: u32,
}

impl D3d11Presenter {
    pub fn new(hwnd: isize, width: u32, height: u32) -> Result<Self, String>;
    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), String>;
    pub fn present_bgra(&mut self, bgra: &[u8], width: u32, height: u32) -> Result<(), String>;
}
```

实现要求：

- 先以 `D3D11CreateDevice` 创建设备/上下文，再用 `CreateDXGIFactory2` 与 `CreateSwapChainForHwnd` 创建交换链；二者均使用 `D3D_DRIVER_TYPE_HARDWARE`、`D3D11_CREATE_DEVICE_BGRA_SUPPORT`。真机曾反馈组合 API `D3D11CreateDeviceAndSwapChain` 返回 `0x887A0001`（技术码 `DXGI_ERROR_INVALID_CALL`），因此不把组合 API 作为唯一创建路径。
- `DXGI_SWAP_CHAIN_DESC1` 使用 `DXGI_FORMAT_B8G8R8A8_UNORM`、`DXGI_SWAP_EFFECT_DISCARD`、双缓冲、非立体、`DXGI_SCALING_STRETCH`、`DXGI_ALPHA_MODE_UNSPECIFIED`；窗口化 `CreateSwapChainForHwnd` 传空 `pFullscreenDesc`。
- 视频表面子窗口的扩展样式只允许 `WS_EX_TRANSPARENT`，不得使用 `WS_EX_TOPMOST`。本机探针实测：普通子窗口、孙窗口、隐藏父窗、跨线程创建均可成功创建 HWND 交换链，加入 `WS_EX_TOPMOST` 或 `SetWindowPos(HWND_TOPMOST)` 即返回 `0x887A0001`；Z 序改用 `HWND_TOP`。
- swap chain 格式 `DXGI_FORMAT_B8G8R8A8_UNORM`，`DXGI_SWAP_EFFECT_DISCARD`，窗口化。
- `present_bgra` 创建 `D3D11_USAGE_DYNAMIC` staging texture，`D3D11_CPU_ACCESS_WRITE`，按行拷贝 BGRA。
- 从 swap chain 获取 back buffer，`CopyResource` 后 `Present(1, 0)`。
- 所有 Windows API 错误转成 `String`。

- [ ] **Step 3: 导出模块**

在 `crates/host-windows/src/lib.rs` 加：

```rust
#[cfg(target_os = "windows")]
pub mod d3d11_presenter;
```

- [ ] **Step 4: 写纯逻辑测试**

在 `d3d11_presenter.rs` 加：

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bgra_copy_rejects_short_buffer() {
        let mut dst = [0u8; 32];
        assert!(copy_rows(&mut dst, 8, &[], 2, 2).is_err());
        assert!(copy_rows(&mut dst, 8, &[0; 16], 2, 2).is_ok());
    }
}
```

`copy_rows` 是内部辅助函数，负责校验 `bgra.len() >= width * height * 4`。

- [ ] **Step 5: 验证并提交**

Run: `cargo test -p device-console-host-windows`

Run: `cargo check --workspace`

```bash
git add crates/host-windows/src/d3d11_presenter.rs crates/host-windows/src/lib.rs crates/host-windows/Cargo.toml
git commit -m "feat: 加入 D3D11 presenter"
```

---

### Task 3: 原生解码与呈现接入 stream

**Files:**
- Modify: `apps/desktop/src-tauri/src/video_surface.rs`
- Modify: `apps/desktop/src-tauri/Cargo.toml`

- [ ] **Step 1: 依赖 host decoder/presenter**

在 desktop `Cargo.toml` 确认 `device-console-host-windows` 已依赖；无需新增第三方 crate。

- [ ] **Step 2: 给 `run_native_stream` 传入 mode 与 presenter**

扩展参数：

```rust
    renderer_mode: RendererMode,
    presenter: Arc<Mutex<Option<D3d11Presenter>>>,
```

- [ ] **Step 3: 按模式设置 packet worker**

原生模式下 packet worker 不 emit base64；fallback 模式下保持现有 emit：

```rust
if matches!(renderer_mode, RendererMode::WebCodecsFallback) {
    let _ = worker_app.emit("native-scrcpy-packet", NativeH264Packet { ... });
}
```

- [ ] **Step 4: 收到 config 后创建 decoder**

在主循环读到 `packet.config` 且 decoder 为 `None` 时：

```rust
let mut decoder_guard = decoder.lock().unwrap();
if decoder_guard.is_none() {
    *decoder_guard = Some(H264Decoder::new(width, height, &payload)?);
}
```

- [ ] **Step 5: 每包解码并 present**

```rust
if let Some(frame) = decoder.decode(&payload)? {
    let bgra = frame.to_bgra();
    if let Some(presenter) = presenter.lock().unwrap().as_mut() {
        presenter.present_bgra(&bgra, frame.width, frame.height)?;
    }
}
```

- [ ] **Step 6: 验证并提交**

Run: `cargo test --workspace`

Run: `cargo check --workspace`

```bash
git add apps/desktop/src-tauri/src/video_surface.rs apps/desktop/src-tauri/Cargo.toml
git commit -m "feat: 接入原生 H.264 解码与 D3D11 呈现"
```

---

### Task 4: 前端原生优先与 fallback

**Files:**
- Modify: `apps/desktop/src/features/mirror/MirrorPanel.tsx`
- Modify: `apps/desktop/src/hooks/useMedia.ts`

- [ ] **Step 1: `useMedia.ts` 增加 resize 封装**

```ts
export async function resizeNativeSurface(
  x: number,
  y: number,
  width: number,
  height: number
): Promise<boolean> {
  try {
    const value = await invoke<boolean>("device_console_resize_video_surface", {
      x,
      y,
      width,
      height
    });
    return value === true;
  } catch {
    return false;
  }
}
```

- [ ] **Step 2: `embedRealDevice` 改为原生优先**

流程：

```ts
await setRendererMode("nativePrimary");
const rect = screenRef.current?.getBoundingClientRect();
const surface = await createNativeSurface(...);
if (!surface) throw new Error("native surface failed");
await resizeNativeSurface(...);
const view = await startNativeScrcpy(GATE_DEVICE_SERIAL, NATIVE_SCRCPY_SERVER);
```

- [ ] **Step 3: 原生失败时回退 WebCodecs**

```ts
if (!view) {
  await setRendererMode("webCodecsFallback");
  await destroyNativeSurface();
  await attachNativeVideo(canvas);
  return await startNativeScrcpy(GATE_DEVICE_SERIAL, NATIVE_SCRCPY_SERVER);
}
```

- [ ] **Step 4: 停止时清理两条路径**

保留：

```ts
detachVideoRef.current?.();
await stopNativeScrcpy();
await destroyNativeSurface();
```

- [ ] **Step 5: 验证并提交**

Run: `Set-Location 'D:/Slate/apps/desktop'; npm run build`

Run: `npm test`

```bash
git add apps/desktop/src/features/mirror/MirrorPanel.tsx apps/desktop/src/hooks/useMedia.ts
git commit -m "feat: 原生视频优先并在失败时回退 WebCodecs"
```

---

### Task 5: 真机 Gate 证据

**Files:**
- Modify: `evidence/manifests/native-media-gate-webcodecs-2026-11-20.json`
- Create: `evidence/manifests/native-media-gate-primary-2026-11-20.json`

- [ ] **Step 1: 运行自动启动 probe**

Run:

```powershell
$env:DEVICE_CONSOLE_NATIVE_GATE_AUTORUN='1'
$env:DEVICE_CONSOLE_NATIVE_SERIAL='AN2FUT1B24002507'
$env:DEVICE_CONSOLE_NATIVE_SERVER='D:/Slate/evidence/local/scrcpy-v5.0.1/unpacked/scrcpy-win64-v5.0.1/scrcpy-server'
& 'D:/Slate/target/debug/device-console-app.exe'
```

- [ ] **Step 2: 固化证据**

新建 manifest，至少记录：

```json
{
  "status": "native-primary-live-verified-or-failed",
  "renderer": "d3d11-swapchain",
  "device": "AN2FUT1B24002507",
  "scid": "...",
  "port": 0,
  "screenshot": "...",
  "sha256": "...",
  "fallbackUsed": false
}
```

- [ ] **Step 3: 更新 ADR 与 statusReporting**

只有原生主窗证据通过后，才允许把 `nativeMediaGate` 改为 `PASSED`。

```bash
git add evidence/manifests/native-media-gate-primary-2026-11-20.json docs/adr/0002-windows-media.md
git commit -m "test: 验证原生媒体主线"
```
