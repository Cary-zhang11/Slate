# ADR 0003: iOS 真机与 Simulator 可行性（盲开发，能力保持 NOT_RUN）

- Status: `NOT_RUN` / blind development accepted
- Date: 2026-11-23
- 上一份：`0001-foundation-gates.md`、`0002-windows-media.md`

## Decision

在用户没有 Mac 和 iOS 实机/模拟器测试环境的前提下，按用户明确授权盲开发 iOS 真机与 Simulator adapter。实现持续推进，但所有实机、发行与 OS 兼容结论保持 `NOT_RUN`，不得把离线代码或设计文档标为已通过。

Transparent 目标：把平台能力封装在可替换 adapter 中，运行时 readiness 返回 `unknown` 及原因；不把未知私有协议编造为已知接口。

## 路线选择

- **iOS 真机（`crates/ios-device/`）**：独立 adapter，覆盖发现、信任、Developer Mode、配对/会话、安装/启动、镜像、输入、AX。每项结果独立记录，不因发现成功就推断镜像可用。
- **iOS Simulator（`crates/ios-simulator/`）**：独立 adapter，覆盖发现、runtime 校验、创建、启动、部署、镜像、输入、AX。不共享真机未经验证的镜像/输入实现。
- **macOS 宿主（`crates/host-macos/`）**：以 `MacHostReadiness` 统一上报 android_device / android_simulator / ios_device / ios_simulator / media / input / package_install 七类能力，全部 `NOT_RUN`、reason 标注 `blind development`。
- 感知路线优先级：原生 AX（UIAutomation/Accessibility）优先；AX 失败时验证 OCR 降级，并报告来源与限制。镜像失败不得用截图轮询冒充实时媒体通过。

## 阻塞状态表（设计基线，未经实机验证）

`crates/ios-device/src/trust.rs` 已定义 `DeviceTrustState`：

- `Unknown`（未验证）
- `RequiresTrust`（需要信任此电脑）
- `RequiresDeveloperMode`（需要开启 Developer Mode）
- `PairingRequired`（需要配对）
- `ReadyForProbe`（可继续探测）

`crates/ios-simulator/src/lifecycle.rs` 已定义 `SimulatorState`：

- `Unknown` / `MissingRuntime` / `Shutdown` / `Booting` / `Booted`

上述枚举仅为状态机骨架，逐项的「UI 原因 + 恢复提示」与真实设备触发条件尚未实现；后续锁定/DDI/runtime 版本校验、配对会话建立与恢复提示按阶段 01M 任务清单逐项补齐，且每项都须有 Mac 实机证据才能从 `NOT_RUN` 改为通过。

## 版本矩阵（待实测，当前全部 NOT_RUN）

| 维度 | 优先级 | 状态 |
| --- | --- | --- |
| macOS 宿主版本 | 待定 | NOT_RUN |
| Xcode 版本 | 待定 | NOT_RUN |
| iOS 真机版本 | 待定 | NOT_RUN |
| iOS Simulator runtime | 待定 | NOT_RUN |
| WKWebView / VideoDecoder（Mac 投屏） | 待定 | NOT_RUN |
| 签名/公证（发行） | 待定 | NOT_RUN |

真实版本号在取得 Mac 环境后回填；在此之前不臆造兼容矩阵。

## 分发路径边界

- 区分公开 CLI（如 `xcrun simctl`、`devicectl`/`cfgutil` 视版本）与私有接口；私有服务/API 在未实测前标未知。
- 签名、公证与可运行性结论保持 `NOT_RUN`，不复制参考报告当完成实现。

## Consequences

- 优点：Windows WebCodecs 主线推进不被 iOS 实测阻塞；adapter 边界先行，未来取到设备证据后若架构不成立可局部替换，不反向宣称已验证。
- 代价：iOS 侧能力长期处于 `unknown`，任何 UI/文档都必须显示原因而非伪装无设备；发行前必须补 Mac 实机 Gate。
- 复议触发：取得 Mac/iOS 实测环境、或 WebCodecs 主线在 Mac WKWebView 暴露不可接受问题、或用户调整首发平台优先级。