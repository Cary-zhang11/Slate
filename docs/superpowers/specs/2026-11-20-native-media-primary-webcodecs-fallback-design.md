# 原生媒体主线与 WebCodecs 回退设计

日期：2026-11-20  
状态：**已被 2026-11-23 决策取代，仅作历史记录。** 用户 2026-11-23 决定「还是用 web 吧」，WebCodecs Canvas 升级为默认/产品主线，原生 D3D11/HWND 降级为未通过 Gate 的实验备选。本文定义的「原生主线 + Web fallback」架构不再执行；当前口径见 `docs/adr/0002-windows-media.md` 的 Decision 12 与 roadmap 阶段 01W。以下内容保留作为决策演变记录，不代表当前方向或已通过 Gate。

## 1. 背景

Slate 最初的 Windows 方案要求视频走独立原生通路，不逐帧经过 React JSON IPC；Tauri 主窗内嵌的是宿主拥有的原生呈现面，而不是外部 scrcpy 窗口。

真实推进中，直接重父级 scrcpy/SDL 顶层窗口不稳定，原生 HWND/GDI surface 回读为白色。WebCodecs Canvas 随后打通了真机 H.264 → Tauri event → `VideoDecoder` → Canvas 的链路，并已完成真机视频、触摸、按键和 ASCII 文本输入验证。

用户 2026-11-20 确认：恢复原方案为产品主线，当前 WebCodecs Canvas 保留为备选/回退路径。

## 2. 目标

- 产品主线恢复为宿主拥有的原生 decode/render。
- WebCodecs Canvas 保留为已验证 fallback，用于原生路径不可用时回退和控制输入验证。
- 控制输入继续复用 scrcpy control socket，不因渲染路线切换而重写。
- 明确排除不稳定路径，避免重复踩坑。
- 在不伪造 Gate 结果的前提下，为后续实现建立验收口径。

## 3. 非目标

- 不把 WebCodecs Canvas 宣称为原生 HWND/GDI 或 D3D11/DirectComposition 通过。
- 不恢复 `SetParent` 外挂 scrcpy/SDL 顶层窗口作为产品路径。
- 不继续以 GDI 回读成功作为原生呈现目标。
- 不在本设计中实现具体 D3D11/DirectComposition 代码。
- 不修改文本输入、失焦释放或 ADB 共存的实现范围。

## 4. 目标架构

### 4.1 原生主线

```text
Android / AVD
  └── scrcpy-server v5.0.1 H.264
        └── Rust host 接收视频包
              └── 宿主原生解码（D3D11VA 或等价）
                    └── 宿主拥有的原生表面
                          └── Tauri 主窗内嵌呈现
```

要求：

- Rust host 拥有视频 socket、解码器、呈现面和生命周期。
- 视频帧不逐帧经过 React JSON IPC。
- React 只提交窗口区域、尺寸、DPI 和输入事件。
- 呈现面由宿主创建和销毁，不重父级 scrcpy/SDL 顶层窗口。
- 原生路径必须覆盖焦点、遮挡、缩放、DPI、多屏、旋转、GPU 重建和退出清理。

### 4.2 WebCodecs fallback

```text
scrcpy H.264 packet
  └── Tauri event(base64 payload)
        └── 前端 VideoDecoder
              └── Canvas 2D / OffscreenCanvas 绘制
```

用途：

- 原生路径初始化失败时回退。
- 控制输入验证和 UI 联调的快速通道。
- 继续保持现有已验证证据不丢失。

WebCodecs 不作为以下事项的证据：

- 原生 HWND/GDI 呈现通过。
- D3D11/DirectComposition 呈现通过。
- Windows Native Media Gate 通过。

## 5. 组件职责

### Rust host

- 启动 scrcpy server、ADB reverse、视频 socket 和控制 socket。
- 解析 H.264 packet。
- 管理原生解码器与原生呈现面。
- 管理 active touch/key、失焦释放和断连清理。
- 向上级报告当前 renderer：`native-primary` 或 `webcodecs-fallback`。

### React UI

- 提供设备列表、状态、文本输入面板和控制按钮。
- 将 canvas/宿主区域的指针事件转换为设备坐标。
- 不承载原生视频逐帧数据。
- fallback 模式下负责 WebCodecs 解码和 Canvas 绘制。

### 控制链路

- 继续复用 `scrcpy_control.rs` 中的 key/touch/text/set-clipboard/back 消息。
- 渲染路线切换不应改变控制消息格式。
- 失焦释放命令与渲染路线无关。

## 6. 排除路径

- `SetParent` scrcpy/SDL 顶层窗口：仅诊断，不作为产品路径。
- HWND/GDI 回读白色路径：不作为产品路径。
- 外挂窗口截图冒充主窗嵌入：禁止。
- 固定 FPS 或重复静帧宣称流畅：禁止。

## 7. 验收口径

原生主线只有同时满足以下条件才可标记通过：

1. 真机 H.264 流在 Tauri 主窗的宿主原生表面上持续显示。
2. 画面非白，滚动/动画场景下有持续变化证据。
3. 主窗焦点、遮挡、最小化/恢复、缩放正常。
4. 100/125/150/200% DPI、多屏和旋转后坐标一致。
5. key/touch/text 控制输入仍可用。
6. 失焦释放和断连清理仍可用。
7. ADB 共存和安装包运行通过。
8. 证据 manifest 记录 scid、端口、版本、哈希、截图和失败场景。

WebCodecs 已验证通过的部分只作为 fallback 已验证，不替代上述条件。

## 8. 迁移策略

- 当前 WebCodecs 实现保留，不删除。
- 先写原生主线实现计划和 Gate 实验，不直接切换默认路径。
- 原生路径在实验配置中先跑通，再决定是否设为默认。
- 默认切换前，UI 状态仍可显示 `live-preview-controlled`，但 manifest 必须标记 `nativeMediaGate: NOT_RUN`。
- 原生路径出现不可恢复错误时允许显式回退到 WebCodecs，并记录回退原因。

## 9. 风险

- D3D11/DirectComposition 与 Tauri WebView 的窗口层级、焦点和 DPI 协调成本高。
- GPU 重建和最小化恢复可能引入新的生命周期问题。
- 控制输入坐标需要从 React/窗口坐标映射到原生呈现面，旋转和 DPI 下容易出错。
- 原生路线实现期间，WebCodecs fallback 不能退化，否则控制输入验证会失去基线。
