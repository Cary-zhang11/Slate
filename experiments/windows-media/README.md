# Windows 原生媒体实验

本目录实现阶段 01W 的离线契约和验收场景。当前没有真实视频采集、解码器、原生呈现、设备输入或桌面应用；离线测试成功不代表投屏 Gate 通过。Node 仅用于可运行的行为契约，生产媒体后端仍需在原生实验中选择。

Gate 总状态目前为 `BLOCKED`：本机 Windows SDK 和 CMake 未在检查位置/PATH 找到，scrcpy 不在 PATH，且尚无可检查的匹配 client/server artifacts。物理 Android、官方 AVD、ADB 共存、媒体呈现和打包子项仍为 `NOT_RUN`，没有通过任何真实设备门槛。只读主机记录位于 git-ignored `evidence/local/windows-media/host-readiness.json`。

## 运行测试

在仓库根目录运行，使用现有 Node >=22，无需安装依赖：

```powershell
npm run test:media
```

`npm test` 同时运行阶段 00 预检测试和本目录测试。测试不会启动 ADB、模拟器，或调用 scrcpy。

## 已实现的契约

### 点击坐标

`src/input/viewport.mjs` 的 `mapViewportPoint` 接收同一 CSS 像素空间中的指针与视口、当前编码方向的视频尺寸及布局代数，按 contain 等比例映射到视频整数像素。

- 黑边和视口外点返回 `null`。
- 拒绝过期布局代数，旋转、尺寸和布局变化时由调用方推进代数。
- 不对视频再次逆旋转，不将 CSS 坐标单独乘上 DPI。
- 这不是原生设备坐标或真实 DPI 验证；scrcpy 控制报文仍需对选定源码版本单独实现和验证。

### 输入生命周期

`src/input/lifecycle.mjs` 的 `InputLifecycle` 跟踪当前按下的键和触点，并在焦点丢失、断连、取消或人工接管时生成一次性的释放事件。

- 同一个键重复 `keyDown` 只产生一个 `keyup`。
- `touchMove` 必须对应已存在的触点，否则抛 `UNKNOWN_TOUCH`。
- `focusLost()` / `disconnect()` / `cancel()` / `takeover()` 分别带原因释放全部活动输入，重复调用返回空数组。
- 这里只固定状态机与释放事件，不发送真实设备输入，也不验证 IME/中文输入结果。

### 最新解码帧

`src/media/latest-frame.mjs` 的 `LatestFrameMailbox` 只持有一个已解码帧。`offer(frame)` 将帧所有权交给缓冲；替换时释放旧帧，`take()` 将所有权交给呈现者，`close()` 释放未呈现帧并拒收后续帧（立即释放）。

调用方须提供具有 `release()` 的唯一所有权帧，取走的帧由呈现者释放。释放函数应同步完成且不抛出异常。本实验不绑定 GPU 资源；原生 adapter 需验证线程与 GPU 同步要求。

**不能将这一淘汰策略用于编码包。** 编码帧可能依赖前帧，任意丢包会破坏解码链；编码包处理尚未实现。

### 诊断时间线

`src/media/diagnostic-timeline.mjs` 的 `DiagnosticTimeline` 只用宿主单调时钟记录事件序号和场景标记。

- `mark()` 生成冻结事件，宿主时钟倒退时抛 `NON_MONOTONIC_CLOCK`。
- `duration()` 只用宿主时间计算区间，不把未同步的设备时间戳相减。
- `segment()` 按序号返回闭区间事件，便于把卡顿观感与捕获/解码/呈现/输入阶段对齐。
- 这里不采集真实设备时间、日志或帧数据；数值不设通过门槛，只作为诊断证据。

### scrcpy 版本资产

`src/scrcpy/version-assets.mjs` 的 `pinScrcpyAssets` 只接受 `status: "PINNED"` 的清单，并要求 client/server 版本与 `selectedVersion` 完全一致、两者都有 64 位 SHA-256，然后返回可追踪的版本身份。

- `BLOCKED` 清单、版本不一致、缺少哈希都会抛出带 `code` 的错误。
- 这不下载、不验证真实二进制，也不代表某个 scrcpy 版本已被选择；实际来源与许可仍以 [依赖清单](../../evidence/manifests/windows-media-dependencies.json) 为准。
- 该契约只锁定身份，不解析协议；视频头、控制序列化等仍需在选定 commit 后单独实现和验证。

### scrcpy 流元数据

`src/scrcpy/stream-metadata.mjs` 的 `assertStreamMetadata` 接收由上游适配器提供的结构化元数据，并对照已固定版本做最小校验。

- 版本必须等于 `expectedVersion`。
- `codecId` 只接受官方文档列出的 `h264`、`h265`、`av1`、`vp8`、`vp9`。
- 宽高必须是正整数；旋转必须是 `0`、`90`、`180` 或 `270`。
- 这不解析线上字节、不复制私有协议假设，也不代表真实 scrcpy 流已经验证；它只在本实验里固定输入边界。

### 编码包有界队列

`src/scrcpy/encoded-packet-queue.mjs` 的 `EncodedPacketQueue` 用固定容量保存编码包，并按入队顺序交付。

- 容量必须是正整数。
- 队列满时 `offer()` 抛出 `QUEUE_FULL`，由调用方施加回压；不自动丢弃可能破坏参考帧链的编码包。
- 这不解析 H.264/H.265 参考依赖，也不验证真实解码器；它只固定“不无限增长、不任意丢包”的队列边界。

### scrcpy 会话生命周期

`src/scrcpy/session.mjs` 的 `ScrcpySession` 把版本校验、接收状态和自有资源清理放在一个最小状态机里。

- `start()` 先校验元数据版本，成功后进入 `streaming`。
- `disconnect()` / `cancel()` 分别进入 `closed` / `cancelled`，清理函数最多调用一次。
- 非 `streaming` 状态下 `receive()` 抛出 `SESSION_CLOSED`，拒绝迟到编码包。
- 清理函数由调用方注入；这里不启动进程、不操作 ADB、不代表真实 scrcpy server 生命周期已验证。

### scrcpy 管线集成

`src/scrcpy/pipeline.mjs` 把版本校验、有界编码包队列和输入释放串成一个最小管线。

- `start()` 成功后 `receive()` 先检查会话状态，再把编码包交给有界队列。
- 队列满时原样抛出 `QUEUE_FULL`，不静默丢包，也不把回压伪装成成功。
- `cancel()` / `disconnect()` 同时终止会话接收并释放活动输入，返回可发送给设备侧的一次性释放事件。
- 会话本身不再保存编码包；真实进程、socket、解码器和设备输入仍由后续 adapter 实现和验证。

### 编码包分片与关键帧

`src/scrcpy/packet-stream.mjs` 的 `PacketStream` 用显式事件把分片组装成完整编码包。

- 只有 `packet-end` 才交付编码包；孤立的 payload 或 end 会失败关闭。
- 首个可解码包必须是关键帧，否则抛 `KEYFRAME_REQUIRED`。
- 关键帧之后允许 delta 包；该契约不解析真实线上字节，也不判断 H.264/H.265 参考依赖。
- 它用于固定“未完成包不提交、无关键帧不提交”的输入边界。

## 工具和上游状态

本机只读检查发现 Android SDK、Android 35 x86_64 镜像和 MSVC 19.29 编译器文件；Windows SDK、Rust/Cargo、CMake 和 scrcpy 当前不可用或未在检查位置/PATH 找到。MSVC 文件不构成完整可用的原生构建环境。未运行原生构建。

2026-11-19 使用 `git ls-remote` 解析上游候选 `Genymobile/scrcpy` 的 `v5.0.1`：

- tag object: `a0c27ff382c411af1301dcc1cd8205c9aeb81996`
- peeled source commit: `a60891aea193d92e7e5c3942700eca63f9d19a5f`

这只是候选来源记录，并未选择产品发行版本。随后 raw 源码读取与浅克隆超时，尚未完成源码审查、client/server 匹配、产物 SHA-256 或协议兼容验证。因此本轮没有依据该版本编写视频解析器，也没有下载或运行 scrcpy 二进制。

2026-11-19 后续只读取证见 [scrcpy 源码/协议/许可复核](../../docs/reviews/2026-11-19-scrcpy-source-license-review.md)：官方许可证为 Apache-2.0；client/server 协议是内部协议且必须完全同版本；`master/doc/develop.md` 当前自述协议 4.0，而搜索摘要出现 release 3.3.1。候选 `v5.0.1` 仍是未选择记录，不得据此直接写解析器。版本资产与 Gate 状态见 [ADR 0002](../../docs/adr/0002-windows-media.md) 和 [依赖清单](../../evidence/manifests/windows-media-dependencies.json)。

## 真实 Gate 状态

| 项目 | 状态 |
|---|---|
| Windows Native Media 总 Gate | `BLOCKED`：缺 SDK/build system 与可审查的匹配 scrcpy client/server artifacts |
| Android 真机实时视频与输入 | `NOT_RUN` |
| 官方 AVD 实时视频与输入 | `NOT_RUN` |
| 视频协议、硬解及原生主窗口呈现 | `NOT_RUN` |
| 中文输入、焦点释放、真实 DPI/多屏 | `NOT_RUN` |
| ADB 共存、断连/睡眠恢复 | `NOT_RUN` |
| 实际安装包与发行依赖 | `NOT_RUN` |

投屏目标是画面连续、操作跟手；FPS、帧间隔、队列与资源趋势只作诊断，不设固定帧率门槛。

后续按 [Windows Gate](../../docs/superpowers/plans/2026-11-19-windows-media-gate.md) 和 [场景矩阵](scenarios/mirror-stutter-matrix.md) 推进；版本资产约束见 [ADR 0002](../../docs/adr/0002-windows-media.md)。Mac/iOS 使用 [独立矩阵](../macos-device/README.md)，不能从 Windows 离线测试推定通过。
