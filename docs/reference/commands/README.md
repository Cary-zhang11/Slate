# 常用指令

工作目录统一为 `D:\Slate`（scrcpy.exe 等路径按此目录解析）。以下命令均为 PowerShell。

## 开发模式（改代码时用这个，一行解决）

```powershell
cd D:\Slate\apps\desktop; npm run tauri dev
```

这一条命令自动完成：启动 Vite（1420 端口）→ `cargo run` 编译并打开窗口 → 监听源码变化。
- 改前端 `.tsx/.ts/.css`：刷新页面即可，不用 `npm run build`
- 改 Rust `.rs`：自动重编译并重启应用
- 停止：在运行命令的终端按 **Ctrl+C**

Tauri 配置已配套（`vite.config.ts` 固定 1420 端口，即 Tauri 默认 devUrl），实测可直接运行。

## 渲染模式

默认 **WebCodecs**：画面画在 WebView 内的 canvas 上，无需独立窗口，触摸/点击走普通 DOM 事件。按 F9 启动真机视频即走此模式。

原生 D3D11 路径保留为实验开关：`apps/desktop/src/features/mirror/MirrorPanel.tsx` 顶部的 `USE_NATIVE_RENDERER = false`，改为 `true` 可切回原生。原生路径存在窗口对齐/点击穿透等未解决问题，非实验不要开启。

## 直接运行已编译的 exe（非开发模式，不会热重载）

```powershell
# 改过 Rust 代码后必须先构建
cd D:\Slate; cargo build -p device-console-app

# 改过前端代码后必须先构建（Tauri 打包的是 dist 静态文件）
cd D:\Slate\apps\desktop; npm run build

# 启动（必须回到 D:\Slate，scrcpy.exe 路径按此解析）
cd D:\Slate; Start-Process .\target\debug\device-console-app.exe

# 启动并把错误日志写到文件（排查问题用）
cd D:\Slate; Start-Process .\target\debug\device-console-app.exe -RedirectStandardError .\evidence\local\app.stderr.log

# 停止应用
Stop-Process -Name device-console-app -Force
```

注意：直接运行 exe 是上次构建的快照，改任何代码都不会自动生效。**改代码时优先用上面的开发模式**，只有验证打包后的行为才用这种方式。

启动后在应用窗口按 **F9** 开始真机投屏（默认 WebCodecs 模式，画面画在手机框内的 canvas 上）。

## 设备与 scrcpy

```powershell
# 查看 ADB 设备（确认 AN2FUT1B24002507 已授权连接）
adb devices

# 直接启动 scrcpy 5.0.1 原生客户端（独立窗口，不经过我们的应用）
& 'D:\Slate\evidence\local\scrcpy-v5.0.1\unpacked\scrcpy-win64-v5.0.1\scrcpy.exe' -s AN2FUT1B24002507

# 查看 scrcpy 版本
& 'D:\Slate\evidence\local\scrcpy-v5.0.1\unpacked\scrcpy-win64-v5.0.1\scrcpy.exe' --version
```

注意：设备同一时间只能被一个 scrcpy 会话抓屏。如果外部已有 scrcpy/QtScrcpy 占着设备，应用内的投屏会失败，表现为日志里 `Capture/encoding error`。

## 测试

```powershell
# 全量测试
cd D:\Slate; cargo test --workspace

# 只测解码器抓包回归（真机抓包数据）
cd D:\Slate; cargo test -p device-console-host-windows --test h264_decode_from_capture
```

## 渲染模式环境变量（历史 / 实验）

WebCodecs 已是默认路径，无需任何环境变量即可使用。旧环境变量 `DEVICE_CONSOLE_RENDERER=webcodecs` 仅设置 Rust 侧初始值，会被 `embedRealDevice()` 主动调用 `setRendererMode` 覆盖，当前已无实际作用。

原生 D3D11 路径是未通过 Gate 的实验备选：把 `MirrorPanel.tsx` 的 `USE_NATIVE_RENDERER` 改为 `true` 可切回。除非专门做原生实验，否则不要开启。

## 诊断开关

这些是开发期临时开关，验证完应移除：

| 环境变量 | 用途 |
|---|---|
| `SLATE_MFT_TRACE=1` | 打印 MFT 解码的 HRESULT、stream change、stride |
| `SLATE_DUMP_H264=1` | 把收包写入目录（config.bin / key.bin / delta-*.bin） |
| `DEVICE_CONSOLE_SCRCPY_STDERR=<路径>` | 把外部 scrcpy.exe 的 stderr 写到文件 |
| `DEVICE_CONSOLE_DEBUG_LOG=<路径>` | media.rs 的 trace 输出 |
