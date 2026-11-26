# DirectComposition 视频呈现 — 阶段 1~2 实现计划

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 抽出 `VideoPresenter` 抽象并把现有 popup 实现放进去（零行为变化），随后在空白页验证"透明 WebView2 盖在 DirectComposition 交换链上，能点、能输入"，以决定是否继续后续阶段。

**Architecture:** 业务代码（`video_surface.rs`）只依赖 `VideoPresenter` trait。现有 `D3d11Presenter` 保持为渲染核心（NV12 着色器、`present_nv12`、`resize`），trait 把"视频画在哪"与"怎么渲染"分开。阶段 2 在 wry fork 中给 `create_controller()` 加合成分支，并用一个独立实验程序验证。

**Tech Stack:** Rust 1.100、`windows` 0.62.2（`host-windows` crate）、`windows-sys` 0.61（Tauri 应用）、wry 0.57.3（待 fork）、`webview2-com-sys` 0.39.1。

**Spec:** `docs/superpowers/specs/2026-11-26-directcomposition-video-design.md`
**ADR:** `docs/adr/0004-windows-native-reopen-directcomposition.md`

---

## 范围说明

本计划**只覆盖 spec 第 9 节的第 1、2 步**，原因：

- 第 2 步是止损点：若中文输入在合成模式下无法解决，spec 与 ADR 0004 都规定停止本方案、转 WinUI 3。在此之前写出第 3~5 步的代码，会在止损时作废。
- 第 1 步产出的 `VideoPresenter` 抽象对两条路线都有价值，不是沉没成本。

第 3 步（接入真实视频）起，待第 2 步结论出来后另写计划。

## 现状基线（已核实，供实现者定位）

| 事实 | 位置 |
|---|---|
| 渲染核心 `D3d11Presenter`：`new(hwnd, w, h)`、`resize(w, h)`、`present_nv12(&DecodedFrame)`、`present_bgra(...)` | `crates/host-windows/src/d3d11_presenter.rs:32-225` |
| 交换链创建：`CreateSwapChainForHwnd`，flip model | `d3d11_presenter.rs:84-107` |
| 状态里持有 presenter：`Arc<Mutex<Option<D3d11Presenter>>>` | `apps/desktop/src-tauri/src/video_surface.rs:109` |
| popup 窗口创建 + presenter 初始化 | `video_surface.rs:1543-1622`（`create_surface_under`） |
| 销毁 | `video_surface.rs:1624-1662`（`destroy_current`） |
| 呈现调用点（收包线程） | `video_surface.rs:1127-1133` |
| resize 调用点（两处） | `video_surface.rs:1691-1695`、`1777-1781` |
| 渲染模式枚举 `RendererMode { NativePrimary, WebCodecsFallback }` | `video_surface.rs:48-59` |
| 现有 Rust 测试 | `video_surface.rs` 内 7 个；`d3d11_presenter.rs` 内若干 |
| Rust 包名 | `device-console-app`（Tauri 应用）、`device-console-host-windows` |
| Node 测试命令 | `npm test`（仅契约/校验，不覆盖 Rust 与前端） |
| 前端无单测框架 | `apps/desktop` 的 package.json 无 test 脚本 |

**测试策略说明：** 前端没有单测框架，本计划不引入。Rust 侧用 `cargo test`。凡是需要真实窗口/GPU 的验证，用现有的 `create_surface_under_initializes_presenter_for_real_hwnd` 模式（真实 HWND 端到端测试）。

## 文件结构

阶段 1：

| 文件 | 动作 | 职责 |
|---|---|---|
| `crates/host-windows/src/presenter.rs` | 新建 | `VideoPresenter` trait 定义、`PresenterRect`、`PresenterKind` |
| `crates/host-windows/src/lib.rs` | 修改 | 声明 `presenter` 模块（Windows 与非 Windows 都可见，trait 不依赖平台） |
| `crates/host-windows/src/d3d11_presenter.rs` | 修改 | `D3d11Presenter` 实现 `VideoPresenter`；保持原有公开方法不变 |
| `apps/desktop/src-tauri/src/video_surface.rs` | 修改 | 状态字段改为 `Box<dyn VideoPresenter>`；三处调用点改走 trait |

阶段 2：

| 文件 | 动作 | 职责 |
|---|---|---|
| `experiments/dcomp-blank/` | 新建 | 独立实验 crate，不进主工作区，验证合成模式可行性 |
| `vendor/wry/` 或外部 fork | 新建 | wry 0.57.3 fork，仅改 `create_controller()` |
| `Cargo.toml`（根） | 修改 | `[patch.crates-io]` 指向 fork（**仅在 Task 6 通过后才合入主分支**） |

---

# 阶段 1：抽出 VideoPresenter

## Task 1: 定义 trait 与类型

**Files:**
- Create: `crates/host-windows/src/presenter.rs`
- Modify: `crates/host-windows/src/lib.rs`

设计要点：spec 第 4 节规定方法为 `attach(host)`、`set_rect(rect_css, scale)`、`present(frame)`、`resize()`、`detach()`。但现有代码中，popup 的"窗口创建与跟随"由 `create_surface_under` + `SurfaceTracker` 负责，渲染由 `D3d11Presenter` 负责。**本阶段 trait 只抽象"渲染 + 尺寸"这一侧**，窗口生命周期（attach/detach）暂留在 `video_surface.rs`，避免一次改动过大。attach/detach 在阶段 3 引入合成呈现时再补，届时有第二个实现可对照，抽象才不会凭空设计。

- [ ] **Step 1: 写失败测试**

新建 `crates/host-windows/src/presenter.rs`，只放测试，让它先失败：

```rust
#[cfg(test)]
mod tests {
    use super::*;

    struct Recorder {
        resized: Vec<(u32, u32)>,
        presented: usize,
    }

    impl VideoPresenter for Recorder {
        fn kind(&self) -> PresenterKind {
            PresenterKind::Popup
        }
        fn resize(&mut self, width: u32, height: u32) -> Result<(), String> {
            self.resized.push((width, height));
            Ok(())
        }
        fn present_nv12(&mut self, _frame: Nv12Frame<'_>) -> Result<(), String> {
            self.presented += 1;
            Ok(())
        }
    }

    #[test]
    fn trait_object_dispatches_resize_and_present() {
        let mut boxed: Box<dyn VideoPresenter> = Box::new(Recorder {
            resized: vec![],
            presented: 0,
        });
        boxed.resize(640, 480).unwrap();
        assert_eq!(boxed.kind(), PresenterKind::Popup);
        // 2x2 NV12：Y 面 2 行 stride 2，UV 面 1 行 stride 2。
        let data = [0u8; 6];
        let frame = Nv12Frame {
            width: 2,
            height: 2,
            stride: 2,
            plane_height: 2,
            data: &data,
        };
        boxed.present_nv12(frame).unwrap();
    }

    #[test]
    fn nv12_frame_computes_uv_offset_from_plane_height() {
        // 解码器会把编码尺寸对齐，plane_height 可能大于 height，
        // UV 面起点必须按 plane_height 算，不能按 height。
        let data = [0u8; 24];
        let frame = Nv12Frame {
            width: 4,
            height: 2,
            stride: 4,
            plane_height: 4,
            data: &data,
        };
        assert_eq!(frame.uv_offset(), 16);
    }

    #[test]
    fn presenter_kind_has_stable_labels() {
        assert_eq!(PresenterKind::Popup.label(), "popup");
        assert_eq!(PresenterKind::Composition.label(), "composition");
    }
}
```

- [ ] **Step 2: 运行确认失败**

Run: `cargo test -p device-console-host-windows presenter:: 2>&1 | Select-Object -Last 15`
Expected: 编译失败，`cannot find trait VideoPresenter` / `cannot find type Nv12Frame`（模块尚未被 lib.rs 声明，也可能报 `unresolved module`）。

- [ ] **Step 3: 确认帧类型（已核实，无需再查）**

`DecodedFrame`（`h264_decoder.rs:17-25`）字段为 `width`、`height`、`stride`、`plane_height`、`nv12: Vec<u8>`，拥有数据。`D3d11Presenter::present_nv12`（`d3d11_presenter.rs:225`）按 `stride * plane_height.max(height)` 切分 Y/UV 两面，且 `plane_height` 可能因解码器对齐而大于 `height`（例如 2340 对齐为 2352）。

因此 trait 的帧类型必须是**单块缓冲 + stride + plane_height 的借用视图**，才能零拷贝对应到 `DecodedFrame`。**不得**把 Y/UV 拆成两个切片：那无法零拷贝还原，每帧将多一次约 3.8MB 拷贝，违背"零行为变化"。

- [ ] **Step 4: 写最小实现**

在 `presenter.rs` 文件顶部（测试模块之前）加入：

```rust
//! 视频呈现抽象。
//!
//! 业务代码只依赖 [`VideoPresenter`]，不感知画面具体落在 popup 窗口、
//! DirectComposition visual 还是 NSView。本阶段只抽象"渲染 + 尺寸"；
//! 窗口生命周期（attach/detach）待第二个实现出现后再补。

/// 一帧 NV12 的借用视图：单块缓冲，Y 面后紧跟 UV 面。
///
/// 与 `DecodedFrame` 字段一一对应，从它构造不发生拷贝。`plane_height`
/// 可能大于 `height`（解码器对齐编码尺寸），UV 面起点必须按它计算。
#[derive(Clone, Copy)]
pub struct Nv12Frame<'a> {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub plane_height: u32,
    pub data: &'a [u8],
}

impl Nv12Frame<'_> {
    pub fn uv_offset(&self) -> usize {
        self.stride as usize * (self.plane_height.max(self.height) as usize)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresenterKind {
    Popup,
    Composition,
}

impl PresenterKind {
    /// 写入 `fallback_reason` 与状态栏的稳定标识，不可随意改名。
    pub fn label(self) -> &'static str {
        match self {
            PresenterKind::Popup => "popup",
            PresenterKind::Composition => "composition",
        }
    }
}

pub trait VideoPresenter: Send {
    fn kind(&self) -> PresenterKind;
    fn resize(&mut self, width: u32, height: u32) -> Result<(), String>;
    fn present_nv12(&mut self, frame: Nv12Frame<'_>) -> Result<(), String>;
}
```

在 `crates/host-windows/src/lib.rs` 的 `pub mod readiness;` 之前加一行：

```rust
pub mod presenter;
```

- [ ] **Step 5: 运行确认通过**

Run: `cargo test -p device-console-host-windows presenter:: 2>&1 | Select-Object -Last 10`
Expected: 三个测试均 `ok`：`trait_object_dispatches_resize_and_present`、`nv12_frame_computes_uv_offset_from_plane_height`、`presenter_kind_has_stable_labels`

- [ ] **Step 6: 提交**

```bash
git add crates/host-windows/src/presenter.rs crates/host-windows/src/lib.rs
git commit -m "feat(host-windows): 新增 VideoPresenter trait 与 Nv12Frame

Nv12Frame 与 DecodedFrame 字段对应，可零拷贝借用；
仅抽象渲染与尺寸，窗口生命周期待合成实现出现后再补。"
```

---

## Task 2: D3d11Presenter 实现 trait

**Files:**
- Modify: `crates/host-windows/src/d3d11_presenter.rs`（在 `impl D3d11Presenter` 块之后追加 `impl VideoPresenter`）
- Test: 同文件 `mod tests`

关键约束：**`present_nv12` 现有签名接收 `&DecodedFrame`（`d3d11_presenter.rs:225`）**。trait 用的是 `Nv12Frame`。两者字段一一对应（`width`/`height`/`stride`/`plane_height` + 整块 `nv12`），转换是零拷贝的切片借用。**不得改动 `present_nv12` 原有逻辑**，以保证零行为变化。

- [ ] **Step 1: 写失败测试**

在 `d3d11_presenter.rs` 的 `mod tests` 末尾追加：

```rust
    #[test]
    fn d3d11_presenter_reports_popup_kind() {
        // 类型层面验证：D3d11Presenter 可作为 trait 对象使用。
        fn assert_presenter<T: crate::presenter::VideoPresenter>() {}
        assert_presenter::<D3d11Presenter>();
    }
```

- [ ] **Step 2: 运行确认失败**

Run: `cargo test -p device-console-host-windows d3d11_presenter_reports_popup_kind 2>&1 | Select-Object -Last 12`
Expected: 编译失败，`the trait bound D3d11Presenter: VideoPresenter is not satisfied`

- [ ] **Step 3: 改 present_nv12 签名并实现 trait（零拷贝）**

`present_nv12` 现收 `&DecodedFrame`，而 `DecodedFrame` 拥有 `Vec<u8>`。若在 trait 实现里把借用的 `Nv12Frame` 转回 `DecodedFrame`，每帧要 `to_vec()` 拷约 3.8MB（2340x1080 NV12），**这是热路径上的新增开销，违背零行为变化，不得采用**。

正确做法：把 `D3d11Presenter::present_nv12` 的签名改为收 `Nv12Frame<'_>`，函数体只改取字段的几处：

1. `d3d11_presenter.rs:225` 签名改为
   ```rust
   pub fn present_nv12(&mut self, frame: crate::presenter::Nv12Frame<'_>) -> Result<(), String> {
   ```
2. `:236` 的 `uv_offset` 计算改为 `let uv_offset = frame.uv_offset();`
3. `:237`、`:240`、`:254`、`:262` 中所有 `frame.nv12` 改为 `frame.data`。
4. 文件内引用 `DecodedFrame` 的 `use` 若不再有其他用处（`present_bgra` 不用它），一并移除，避免 unused 警告。

然后在 `impl D3d11Presenter { ... }` 块结束之后追加 trait 实现，直接转发：

```rust
impl crate::presenter::VideoPresenter for D3d11Presenter {
    fn kind(&self) -> crate::presenter::PresenterKind {
        crate::presenter::PresenterKind::Popup
    }

    fn resize(&mut self, width: u32, height: u32) -> Result<(), String> {
        D3d11Presenter::resize(self, width, height)
    }

    fn present_nv12(&mut self, frame: crate::presenter::Nv12Frame<'_>) -> Result<(), String> {
        D3d11Presenter::present_nv12(self, frame)
    }
}
```

在 `h264_decoder.rs` 的 `impl DecodedFrame` 块内新增零拷贝视图方法，供调用方使用：

```rust
    /// 零拷贝视图，供 VideoPresenter 使用。
    pub fn as_frame(&self) -> crate::presenter::Nv12Frame<'_> {
        crate::presenter::Nv12Frame {
            width: self.width,
            height: self.height,
            stride: self.stride,
            plane_height: self.plane_height,
            data: &self.nv12,
        }
    }
```

- [ ] **Step 4: 运行确认通过，并跑全量回归**

Run: `cargo test -p device-console-host-windows 2>&1 | Select-Object -Last 15`
Expected: 全部通过。

Run: `cargo build -p device-console-host-windows 2>&1 | Select-String -Pattern 'error|warning: unused' | Select-Object -First 10`
Expected: 无 error、无新增 unused。

- [ ] **Step 5: 提交**

```bash
git add crates/host-windows/src/d3d11_presenter.rs crates/host-windows/src/h264_decoder.rs
git commit -m "feat(host-windows): D3d11Presenter 实现 VideoPresenter（零拷贝）

present_nv12 改收 Nv12Frame 借用视图，字段与 DecodedFrame 一一对应，
不引入每帧拷贝；DecodedFrame::as_frame 提供视图。渲染逻辑不变。"
```

---

## Task 3: video_surface.rs 改走 trait

**Files:**
- Modify: `apps/desktop/src-tauri/src/video_surface.rs`（`:109`、`:1127-1133`、`:1691-1695`、`:1777-1781`、`:1717-1733`）

这是阶段 1 唯一动到 2165 行大文件的一步，**改动必须是机械替换**：只换类型与调用，不重排、不重构其他逻辑。

- [ ] **Step 1: 记录改动前基线**

Run: `cargo test -p device-console-app 2>&1 | Select-Object -Last 20`
Expected: 记录通过的测试数。已知现有 7 个测试：`video_surface_ex_style_avoids_topmost_which_breaks_dxgi_swap_chain`、`create_surface_under_initializes_presenter_for_real_hwnd`、`release_messages_drain_active_inputs`、`release_messages_are_empty_when_no_active_input`、`release_control_inputs_returns_generated_message_count`、`non_ascii_text_requires_paste`、`renderer_mode_from_env_defaults_to_native`。

若基线本身有失败，**停下并报告**，不要在失败基线上继续改。

- [ ] **Step 2: 写失败测试（锁定类型）**

在 `video_surface.rs` 的 `mod tests` 末尾追加：

```rust
    #[test]
    fn state_presenter_slot_holds_trait_object() {
        use device_console_host_windows::presenter::VideoPresenter;
        let state = NativeSurfaceState::default();
        let guard = state.presenter.lock().unwrap();
        let slot: &Option<Box<dyn VideoPresenter>> = &*guard;
        assert!(slot.is_none());
    }
```

- [ ] **Step 3: 运行确认失败**

Run: `cargo test -p device-console-app state_presenter_slot_holds_trait_object 2>&1 | Select-Object -Last 12`
Expected: 编译失败，类型不匹配：`expected Option<Box<dyn VideoPresenter>>, found Option<D3d11Presenter>`

- [ ] **Step 4: 机械替换**

1. 文件顶部 `use` 区域加入：
   ```rust
   use device_console_host_windows::presenter::VideoPresenter;
   ```
2. `:109` 将
   ```rust
   presenter: Arc<Mutex<Option<D3d11Presenter>>>,
   ```
   改为
   ```rust
   presenter: Arc<Mutex<Option<Box<dyn VideoPresenter>>>>,
   ```
3. `:1718` 闭包返回类型里含 `D3d11Presenter`，保持不动；只在 `:1733` 写状态时装箱：
   ```rust
   *presenter_guard = Some(Box::new(presenter));
   ```
   `:1733` 原文是 `*presenter_guard = Some(presenter);`，仅加 `Box::new`。
4. `:1127-1133` 呈现调用：`active.present_nv12(&frame)` 的 `frame` 是 `DecodedFrame`，改为 `active.present_nv12(frame.as_frame())`（Task 2 Step 3 已新增该方法）。注意 `frame` 此刻是 `Option<(u64, DecodedFrame)>` 解出的拥有型值，`as_frame()` 借用即可，不产生拷贝。
5. `:1691-1695`、`:1777-1781` 两处 `presenter.resize(width, height)?` 无需改动，trait 方法同名同签名。

- [ ] **Step 5: 运行确认通过 + 全量回归**

Run: `cargo test -p device-console-app 2>&1 | Select-Object -Last 20`
Expected: 基线 7 个测试 + 新增 1 个，全部通过。其中 `create_surface_under_initializes_presenter_for_real_hwnd` 必须通过，它验证真实 HWND 路径没有被破坏。

Run: `cargo build -p device-console-app 2>&1 | Select-String -Pattern 'warning: unused|error' | Select-Object -First 10`
Expected: 无新增 `unused` 警告、无 error。

- [ ] **Step 6: 人工冒烟（零行为变化的最终证据）**

自动测试不覆盖"真机出画面"。启动应用，以 `localStorage.setItem("slate.native","1")` 开启原生模式，连一台真机，确认：画面出现、触摸可用、窗口缩放视频跟随。**这一步需要人工完成，实现者须在提交说明中写明已做/未做。**

- [ ] **Step 7: 提交**

```bash
git add apps/desktop/src-tauri/src/video_surface.rs
git commit -m "refactor(video_surface): presenter 槽位改为 Box<dyn VideoPresenter>

机械替换，零行为变化；popup 仍是唯一实现。"
```

**阶段 1 完成判据：** Task 1~3 提交完毕，`cargo test -p device-console-host-windows` 与 `cargo test -p device-console-app` 全绿，真机冒烟无回归。

---

# 阶段 2：wry fork 与空白页验证（止损点）

**本阶段的目的是回答一个问题：中文输入法在合成模式下能否正常工作。** 答案为否则停止，不再投入。因此本阶段的代码是**一次性验证程序**，不要求生产质量，也**不合入主应用**。

## Task 4: 搭建 wry fork

**Files:**
- Create: `vendor/wry/`（拷贝自 `~\.cargo\registry\src\...\wry-0.57.3`）

- [ ] **Step 1: 拷贝源码**

Run:
```powershell
$src = "C:\Users\zhangkai15199\.cargo\registry\src\index.crates.io-1949cf8c6b5b557f\wry-0.57.3"
New-Item -ItemType Directory -Force d:/Slate/vendor | Out-Null
Copy-Item -Recurse $src d:/Slate/vendor/wry
Get-ChildItem d:/Slate/vendor/wry | Select-Object -ExpandProperty Name
```
Expected: 列出 `Cargo.toml`、`src` 等。

- [ ] **Step 2: 定位 create_controller**

Run: `Select-String -Path vendor/wry/src/webview2/mod.rs -Pattern 'fn create_controller|CreateCoreWebView2Controller' | ForEach-Object { "$($_.LineNumber): $($_.Line.Trim())" }`
Expected: 找到 `fn create_controller`（约 `:413`）与 `CreateCoreWebView2Controller` 调用。**以实际行号为准，复核时旧文档的行号可能已偏移。**

- [ ] **Step 3: 提交 fork 基线（未改动状态）**

```bash
git add vendor/wry
git commit -m "chore(vendor): 引入 wry 0.57.3 源码作为 fork 基线（未改动）"
```
基线单独提交，使后续 diff 只含补丁本身，便于日后跟进上游。

---

## Task 5: 空白页验证程序

**Files:**
- Create: `experiments/dcomp-blank/Cargo.toml`
- Create: `experiments/dcomp-blank/src/main.rs`

这是**独立 crate**，不加入根 `Cargo.toml` 的 `members`，不影响主应用构建。

验证内容（对应 spec 第 9 节第 2 步）：
1. 窗口里建 DirectComposition 树：视频 visual（纯色交换链即可，如洋红）+ WebView2 合成 visual（透明背景）。
2. WebView2 加载一个含 `<input>` 与可点击按钮的透明页面，页面下半部分留透明洞。
3. 记录：能否点击按钮、能否在 `<input>` 里输入中文（微软拼音）、候选框位置是否正确。

- [ ] **Step 1: 写 Cargo.toml**

```toml
[package]
name = "dcomp-blank"
version = "0.0.0"
edition = "2021"
publish = false

[workspace]

[dependencies]
windows = { version = "0.62.2", features = [
  "Win32_Foundation",
  "Win32_Graphics_Direct3D",
  "Win32_Graphics_Direct3D11",
  "Win32_Graphics_Dxgi",
  "Win32_Graphics_Dxgi_Common",
  "Win32_Graphics_DirectComposition",
  "Win32_UI_WindowsAndMessaging",
  "Win32_System_LibraryLoader",
  "Win32_System_Com",
] }
webview2-com = "0.39"
```

`[workspace]` 空表使其脱离根工作区。**版本号 `webview2-com` 须与 wry 0.57.3 使用的 `webview2-com` 版本一致**，用以下命令核对：
Run: `Select-String -Path vendor/wry/Cargo.toml -Pattern 'webview2-com' -Context 0,3`

- [ ] **Step 2: 确认依赖可解析**

Run: `cd experiments/dcomp-blank; cargo check 2>&1 | Select-Object -Last 15`
Expected: 解析成功，至多因 `main.rs` 缺失报错。若 `Win32_Graphics_DirectComposition` 在 `windows` 0.62.2 中不存在，**停下并报告，不要猜测替代 feature 名**，到 `windows` crate 文档核对。

- [ ] **Step 3: 写 main.rs**

按以下顺序实现，每段完成即 `cargo check`：

1. 注册窗口类、创建顶层窗口（`WS_OVERLAPPEDWINDOW`，**不要** `WS_EX_NOREDIRECTIONBITMAP` 以外的特殊样式；合成目标窗口需要它：`WS_EX_NOREDIRECTIONBITMAP`）。
2. `D3D11CreateDevice` → `IDXGIFactory2::CreateSwapChainForComposition`（`DXGI_ALPHA_MODE_PREMULTIPLIED`）→ 每帧清为洋红色并 `Present`。
3. `DCompositionCreateDevice2` → `CreateTargetForHwnd` → 建根 visual 及两个子 visual；视频 visual `SetContent(swap_chain)`；WebView2 visual 稍后挂接。
4. 用 `CreateCoreWebView2EnvironmentWithOptions` 创建环境，再创建 **合成控制器**（`ICoreWebView2Environment3::CreateCoreWebView2CompositionController`），`SetRootVisualTarget(webview_visual)`。
5. `DefaultBackgroundColor` 设为全透明（`ICoreWebView2Controller2`）。
6. 窗口过程里，把 `WM_MOUSEMOVE/LBUTTON*/MOUSEWHEEL` 转为 `ICoreWebView2CompositionController::SendMouseInput`；`WM_SETFOCUS` 时 `MoveFocus`。
7. 加载内联 HTML：

```html
<body style="margin:0;background:transparent;font:16px sans-serif">
  <div style="padding:12px;background:rgba(255,255,255,.92)">
    <input id="t" placeholder="在此输入中文" style="width:60%;font-size:18px">
    <button onclick="document.title='clicked '+Date.now()">点我</button>
    <div id="log"></div>
  </div>
  <script>
    const t=document.getElementById('t'), log=document.getElementById('log');
    ['compositionstart','compositionupdate','compositionend','input']
      .forEach(e=>t.addEventListener(e,ev=>log.textContent=e+': '+(ev.data??t.value)));
  </script>
</body>
```

页面上半部分有白色面板，下半部分透明，用以肉眼验证"透明处透出洋红视频"。

**此步骤不给出完整 main.rs。** 原因：这是 COM 互操作胶水代码，写死完整实现而不实际编译运行，会产生大量无法验证的错误细节。实现者应按上述 7 点逐段实现并随时编译；每段实现后 `cargo check` 通过再进入下一段。若某一段连续 3 次编译失败，停下并报告当前错误，不要绕过。

- [ ] **Step 4: 运行并按清单人工验证**

Run: `cd experiments/dcomp-blank; cargo run`

逐项记录结果（✅/❌ + 现象）：

| # | 验证项 | 通过判据 |
|---|---|---|
| 1 | 洋红视频可见 | 窗口下半部分透明处显示洋红 |
| 2 | 网页盖在视频上 | 白色面板遮住洋红，面板区域洋红不可见 |
| 3 | 点击按钮 | 点后窗口标题变为 `clicked ...` |
| 4 | 英文输入 | `<input>` 可键入 ASCII |
| 5 | **中文输入：组字** | 微软拼音输入 `nihao`，输入框内出现组字下划线 |
| 6 | **中文输入：候选框位置** | 候选窗出现在输入框附近，而非屏幕角落 |
| 7 | **中文输入：上屏** | 选词后"你好"进入输入框，页面 `log` 显示 `compositionend` |
| 8 | 窗口拖动/缩放 | 视频与网页同步，无错位 |

- [ ] **Step 5: 提交验证程序与结果**

```bash
git add experiments/dcomp-blank
git commit -m "experiment(dcomp-blank): 合成模式空白页验证程序

用于 ADR 0004 第 8 条止损点验证；结果见 docs/superpowers/reviews/。"
```

---

## Task 6: 记录结论并裁决

**Files:**
- Create: `docs/superpowers/reviews/2026-11-26-dcomp-blank-verification.md`
- Modify: `docs/adr/0004-windows-native-reopen-directcomposition.md`（Current State 与 Status）

- [ ] **Step 1: 写验证记录**

记录 Task 5 Step 4 的 8 项结果表、机器信息（Windows 版本、WebView2 运行时版本、输入法名称）、截图文件路径（存 `evidence/local/`，不入库大文件）。**如实记录失败项，不得只写通过项。**

- [ ] **Step 2: 按判据裁决**

| 结果 | 动作 |
|---|---|
| 第 1~8 项全通过 | ADR 0004 Status 改为 `ACTIVE`，Current State 写明"空白页验证通过"；规划第 3 步（接入真实视频）的新计划 |
| 第 5~7 项（中文输入）任一失败 | **触发止损**：ADR 0004 Status 改为 `STOPPED`，记录失败现象与原因；转 WinUI 3 评估。`VideoPresenter`（阶段 1 产物）保留 |
| 仅第 3 项（点击）失败 | 视为可修复问题，先排查 `SendMouseInput` 转发是否遗漏，限时一次排查，无果同样触发止损 |
| 第 8 项失败 | 记录现象，不单独触发止损，但进入后续计划时列为必须解决的风险 |

- [ ] **Step 3: 测量触摸延迟（spec 第 9 节第 2 步要求）**

在同一程序中，于页面按钮的 `pointerdown` 里用 `performance.now()` 记录时间 t1；宿主在 `WM_LBUTTONDOWN` 收到消息时记录 `QueryPerformanceCounter` t0；将两者差值（t1 − t0，需统一时基）作为"宿主到 DOM"的延迟样本，采样 ≥ 50 次，记录 p50/p95。

**注意：** 这只量到"宿主 → DOM"这一段；真实触摸路径还有"DOM → invoke → Rust"一段。本步骤先量第一段，第二段已知来自 WebCodecs 现有路径，可用现有 `rust` 侧 emit 统计对照。结论中须明确写出测的是哪一段，不得把单段数字当作端到端延迟。

- [ ] **Step 4: 提交**

```bash
git add docs/superpowers/reviews/2026-11-26-dcomp-blank-verification.md docs/adr/0004-windows-native-reopen-directcomposition.md
git commit -m "docs: 记录空白页验证结论并更新 ADR 0004 状态"
```

---

## 自查

**1. Spec 覆盖**

| Spec 要求 | 对应任务 |
|---|---|
| 第 4 节 `VideoPresenter` 抽象 | Task 1~3（attach/detach 有意推迟，已说明理由） |
| 第 5 节 wry 补丁 | Task 4（仅 fork 基线；补丁本身在 Task 5 验证可行后再落） |
| 第 9 节第 1 步 | Task 1~3 |
| 第 9 节第 2 步 | Task 4~6 |
| 第 10 节 Gate 1（中文输入）、2（弹层盖视频）、3（拖动缩放） | Task 5 Step 4 的第 2、5~8 项 |
| 第 9 节第 2 步触摸延迟测量 | Task 6 Step 3 |
| 第 5~6 节 DPI 语义、第 7 节输入分流、第 8 节 macOS、第 10 节 Gate 4~9 | **不在本计划**：属第 3 步及以后，待止损点结论 |

**已知缺口（有意为之）：**
- wry 的 `create_controller()` 合成分支补丁本身未在本计划写出。Task 5 的验证程序直接使用 `webview2-com` 创建合成控制器，不经过 wry；因此 wry 补丁的必要性与形态，要等空白页验证成功后才有依据。Task 4 只留 fork 基线。
- Task 5 Step 3 未给完整 `main.rs`，原因已在该步骤说明。

**2. 占位符扫描：** Task 2 Step 4 含"转换方式依赖 Step 1 核对结论"的条件分支，Task 5 Step 3 未给完整代码。两处均为**有明确判据的条件指引**，不是 TBD，但实现者必须先完成前置核对才能落笔。

**3. 类型一致性：** `VideoPresenter`、`Nv12Frame`、`PresenterKind` 在 Task 1 定义，Task 2、3 引用，签名一致。`Nv12Frame` 字段已按 `DecodedFrame`（`h264_decoder.rs:17-25`）核对确定，Task 2 Step 3 的 `as_frame()` 由 `DecodedFrame` 借用构造，无拷贝。

**4. 热路径拷贝：** 已核实 `DecodedFrame` 拥有 `Vec<u8>`。计划明确要求 `present_nv12` 改收 `Nv12Frame` 借用视图，禁止 `to_vec()` 回落，避免每帧约 3.8MB 新增拷贝。
