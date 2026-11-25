# Device Console — 数据与隐私说明

最后核对：2026-11-25（对应代码库当前实现）

## 结论（TL;DR）

Device Console 是一个**本地优先**的 Android 设备调试/投屏/MCP 桥接工具。
**没有任何遥测、分析、崩溃上报或向外部服务器发送数据的代码路径。**
所有设备交互都发生在本机（USB / 本机 adb）或本机回环（MCP stdio / IPC）之上。

## 网络行为

| 类别 | 是否发生 | 说明 |
|---|---|---|
| 遥测 / 分析 / 崩溃上报 | 否 | 代码库中无 telemetry / analytics / Sentry / reqwest 等外呼逻辑 |
| 外部 HTTP API | 否 | 无对远程服务的请求 |
| adb | 本机 | 调用系统 `PATH` 上的 `adb`（应用**不捆绑** adb），仅与本机/本机连接的设备通信 |
| scrcpy（投屏/录屏兜底） | 本机进程 | 应用**不捆绑** scrcpy；由用户提供（`DEVICE_CONSOLE_SCRCPY`）或开发期本机路径，且为本地子进程，不经网络发送数据 |
| MCP 桥接 | 本机 stdio/IPC | bridge 通过标准输入输出与宿主（Claude Code 等）通信，并对 `localhost` 桌面 IPC 加 Bearer 令牌鉴权 |

> 例外说明：`cargo`/`npm` 等**构建期**工具可能联网拉取依赖，但这属于开发环境行为，与分发给最终用户的应用运行时无关。

## 本地存储

应用仅在操作系统约定的应用数据目录（`app_data_dir`，Windows 下为
`%APPDATA%\<bundle>` 一类位置）写入以下内容：

- 连接/会话配置（不含口令之外的敏感凭据）
- 录屏产物（`.mp4`）与截图
- 构建/操作日志（有界，见各模块容量上限）

MCP 会话令牌用于本机回环鉴权；敏感参数在审计摘要中做**脱敏**
（`argument_digest` 以长度+哈希记录，不落明文密钥）。不会读取或上传用户的
通讯录、位置、账号密码等设备个人数据。

## 第三方组件

- 运行时依赖列于 `docs/compliance/sbom.cdx.json`（CycloneDX 1.5）。
- 应用**不重分发** adb 或 scrcpy，因此分发产物不附带二者的再分发许可证义务；
  用户如自行放置 scrcpy，其 Apache-2.0 义务由用户侧承担。
- scrcpy 源码/许可证复核见 `docs/reviews/2026-11-19-scrcpy-source-license-review.md`。

## 待办（诚实标注）

- 仓库根缺少顶层 `LICENSE` / `NOTICE`：**许可证选择属产品/法务决定，需项目所有者拍板**后再补；当前不以默认假设替代。
- SBOM 中 Cargo 依赖许可证字段在离线环境下标注为 `UNKNOWN`（见 `sbom.cdx.json` 的
  `x-slate.cargoSource == "cargo-lock"`）；联网执行 `cargo metadata` 后可回填。
