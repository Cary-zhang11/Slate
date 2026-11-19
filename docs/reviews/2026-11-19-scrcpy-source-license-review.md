# scrcpy 官方源码、协议与许可复核

日期：2026-11-19  
状态：只读联网与本机路径核查；未安装工具、未启动 ADB server、未连接或操作设备。本文是实施证据记录，不是法律意见，也不把 Windows Native Media Gate 改为通过。

## 1. 结论

- scrcpy 官方唯一仓库是 `https://github.com/Genymobile/scrcpy`。搜索结果中的第三方下载站、镜像站、教程站只能作辅助线索，不能作为源码或发布产物来源。
- 官方仓库 LICENSE 明确为 **Apache License, Version 2.0**，版权方为 **Genymobile（2018）** 与 **Romain Vimont（2018-2026）**。
- 官方 `doc/develop.md` 明确：client/server 协议是内部协议，socket 数量、打开顺序和线上格式都可能随版本改变；client 与 server 必须完全同版本，没有向前/向后兼容保证。
- 当前 `master/doc/develop.md` 自述协议版本为 **scrcpy 4.0**；联网搜索摘要同时显示仓库 release 相关文件指向 **3.3.1**。这进一步说明不能依赖 `master` 动态状态，实施时必须固定 commit、版本号、二进制 SHA-256 与协议文档。
- 本机 ADB 版本为 `35.0.2-12147458`，来自 `D:\项目\小工具\platform-tools-latest-windows (1)\platform-tools\adb.exe`。仅执行 `adb version`，未启动 server、未枚举设备。
- Windows Native Media Gate 仍为 `BLOCKED`：本机未发现 Rust/Cargo、CMake、Windows SDK Include、VS2022 BuildTools 或常见路径下的 scrcpy 产物；真实设备/AVD、原生投屏、安装包均未运行。

## 2. 一手资料

| 主题 | 来源 |
|---|---|
| 官方仓库 | `https://github.com/Genymobile/scrcpy` |
| LICENSE | `https://raw.githubusercontent.com/Genymobile/scrcpy/master/LICENSE` |
| 开发文档 | `https://raw.githubusercontent.com/Genymobile/scrcpy/master/doc/develop.md` |
| 本地项目既有约束 | `D:\Slate\docs\reviews\2026-11-19-mirroring-mcp-review.md` §2、§6 |
| 本地路线 | `D:\Slate\docs\superpowers\plans\2026-11-19-device-console-roadmap.md` 阶段 01W |

以上链接指向 `master`，只作为本次核验入口。进入实施前应固定实际引用 revision/commit，不可让主分支变化悄悄改变协议或许可判断。

## 3. 协议入口与架构事实

根据官方 `doc/develop.md`：

1. scrcpy 分为两部分：
   - `scrcpy-server`：在 Android 设备上运行。
   - `scrcpy` client：在主机上运行，负责把 server 推送到设备并启动。
2. 应用层角色与网络层角色相反：
   - 应用层：server 提供视频/音频，client 发送控制。
   - 网络层：client 监听，server 连接 client，以避免竞态与轮询。
3. socket 数量与顺序：
   - 最多 3 路：video、audio、control。
   - 每一项可禁用，但不能全部禁用，因此实际为 1、2 或 3 路。
   - 打开顺序固定：video → audio → control；禁用项跳过。
   - 第一路 socket 先传 metadata（当前主要是设备名称）；forward 模式还会先有一个 dummy byte。
4. 隧道：
   - 默认 `adb reverse localabstract:scrcpy_<SCID> tcp:27183`，主机监听、设备连接。
   - fallback / `--force-adb-forward`：`adb forward tcp:27183 localabstract:scrcpy_<SCID>`，设备监听、主机连接。
   - `<SCID>` 是 31 位随机数，用于多实例并存。
5. 协议稳定性：
   - client/server 协议被视为内部协议，socket 数量、顺序和线上格式都可能变化。
   - server 启动时以 client 版本作为第一个参数；版本不一致即失败。
   - **没有向前或向后兼容保证**。
6. 视频：
   - 默认是 H.264 编码流，由 Android `MediaCodec` 编码。
   - 文档中列出的 codec id 包括 `h264`、`h265`、`av1`、`vp8`、`vp9`。
   - 不是未压缩 RGB 帧；不能把 AVD gRPC RGB 路线当作 scrcpy 主路径事实。

### 对本项目的影响

- Windows Media 实验必须把 client、server、协议文档、commit、SHA-256 作为同一组版本资产锁定。
- 升级 scrcpy 时，握手、视频头、旋转、控制序列化和录制分支都要重跑回归。
- 路线中“AVD 先验证 scrcpy 共享链路，再按需对照 gRPC”与官方架构一致；不得反向假定自研 gRPC RGB 更快。
- 本项目只承诺视频；音频/麦克风仍属未确认范围，虽然上游 scrcpy 支持音频 socket。

## 4. 许可与发行约束

官方 LICENSE 为 Apache License 2.0。关键分发要求：

- 分发原作或衍生作品时必须提供许可证副本。
- 修改过的文件必须带显著变更通知。
- 衍生作品源码形式中必须保留原作品的版权、专利、商标和归属声明；与衍生作品无关的通知可以排除。
- 若上游分发包含 `NOTICE` 文件，衍生作品必须包含其中相关归属声明的可读副本；该要求为条件性触发。
- 可以在自己的修改中添加版权声明或额外许可条款，但原作品仍按 Apache-2.0 条件使用、复制和分发。
- Apache-2.0 不授予使用商号、商标、服务标记或产品名称的许可，只允许合理惯常地描述来源或复制 NOTICE 内容所必需的使用。
- 许可证包含贡献者专利授权，并规定提起专利诉讼时相关专利授权终止。
- 作品按 `AS IS` 提供，无明示或暗示担保；贡献者责任受限。

### 本项目落地要求

1. 若打包 scrcpy client/server 或衍生修改，发布物必须携带：
   - Apache-2.0 LICENSE 副本；
   - 上游版权/归属声明；
   - 如上游存在 `NOTICE`，携带相关 NOTICE 内容；
   - 本项目的修改说明（如有改动）。
2. `docs/compatibility/` 或 SBOM/notices 中记录：
   - 使用的 scrcpy 版本；
   - 官方仓库 commit；
   - client/server 二进制 SHA-256；
   - 来源 URL；
   - 许可文件归档位置。
3. 产品名、UI 文案和文档不得暗示 Genymobile/Romain Vimont 对本项目背书。
4. 本文是工程判断，不替代正式法律/合规审核。

## 5. 本机只读复查

| 项目 | 结果 |
|---|---|
| `cargo` / `rustc` | PATH 未发现；常见 `~/.cargo/bin`、`C:\Program Files\Rustup` 未发现 |
| `cmake` | PATH 未发现；`C:\Program Files\CMake\bin\cmake.exe` 未发现 |
| Windows SDK | `C:\Program Files (x86)\Windows Kits\10\Include` 未发现 |
| VS2022 BuildTools | `C:\Program Files\Microsoft Visual Studio\2022\BuildTools` 未发现 |
| Android Studio | `C:\Program Files\Android\Android Studio` 存在 |
| ADB | PATH 指向 `D:\项目\小工具\platform-tools-latest-windows (1)\platform-tools\adb.exe` |
| ADB 版本 | `Android Debug Bridge version 1.0.41` / `Version 35.0.2-12147458` |
| 运行宿主 | Windows `10.0.26200` |
| Java | `C:\Program Files\Common Files\Oracle\Java\javapath\java.exe` 存在 |
| Node | `D:\node\node.exe` 存在 |
| scrcpy | 常见 `C:\Program Files\scrcpy`、`scoop`、`chocolatey` 路径及 PATH 均未发现 |

复查期间未运行 `adb devices`，未启动 ADB server，未连接手机/模拟器，未安装或下载任何工具。

## 6. Gate 结论

- Windows Native Media Gate：仍为 `BLOCKED`。
- 原因：缺 Rust 工具链、CMake、Windows SDK、VS BuildTools 和配对可用的 scrcpy client/server 产物；原生解码/呈现、窗口嵌入、中文输入、真实设备/AVD、安装包均未验证。
- Mac/iOS：仍为 `NOT_RUN` / 未验证；用户允许盲开发，但不得借用 Windows 或本文的只读结果推定通过。

## 7. 最小授权清单（需用户单独确认后才执行）

在获得授权前，不安装、不下载、不修改系统设置、不启动设备。

1. **Rust 工具链**：安装 rustup + cargo/rustc，并确认目标 `x86_64-pc-windows-msvc`。
2. **Windows 原生构建链**：安装 Visual Studio 2022 C++ Build Tools、Windows 10/11 SDK、CMake，并验证能构建最小 native 示例。
3. **scrcpy 版本资产**：授权从官方 GitHub 仓库获取指定 release/commit 的 client 与 server，记录版本、commit、SHA-256，并归档 LICENSE/NOTICE；或由用户提供已校验的配对产物。
4. **设备验证目标**：指定一台 Android 真机或官方 AVD，并授权在后续阶段进行 USB/Wi-Fi 调试授权、连接与投屏输入验证。
5. **构建链补充**：如进入 Build & Run 阶段，再确认所需 JDK/Android SDK；当前 ADB 版本只说明工具存在，不代替 Build & Run 验证。

本轮不请求上述授权，只记录下一步所需的最小集合。
