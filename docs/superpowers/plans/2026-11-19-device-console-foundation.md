# Device Console Foundation Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 建立只读、可复现的本机工具链预检与证据 Gate，为 Windows/Mac 原生媒体和设备实验提供可信起点。

**Architecture:** 一个无第三方依赖的 Node.js CLI 只运行固定命令 allowlist，以无 shell 子进程、超时和总输出上限进行采样，序列号只计算状态计数、不写入报告。机器专属 JSON 报告只能新建于 git 忽略的 `evidence/local/`；自动化测试运行隔离的子进程，不连接真实设备。

**Tech Stack:** Node.js 22+（执行时复核版本）、ES modules、`node:test`、`node:child_process`、`node:fs/promises`。Node 只用于验证脚本，不预设产品后端。

---

## 先决条件与范围

这是产品路线的阶段 00，不实现桌面 UI、媒体接收器或设备协议，也不宣称任何设备链路已经可用。

- 仓库根目录：`D:\Slate`。
- 工作区当前没有产品源代码和 package manifest；当前 Git 仓库没有任何 commit。除非用户另外授权，不创建提交或重写 Git 历史。
- 执行前检查现有修改；不覆盖、不删除、不移动用户文件。
- 验证 Node 版本。低于 22 时报告并等待/切换已有合适运行时；不自行下载安装。
- 不安装 SDK、驱动或依赖；不接受 SDK licenses；不启动/停止/创建 AVD；不运行 Gradle/Xcode 项目，不启动 ADB server。
- 命令只来自源文件中的固定 allowlist；不能接受可执行文件、工作目录、参数或环境变量覆盖。
- 不记录 hostname、用户名、设备标识、设备元数据、项目路径、环境变量、stderr 或原始命令输出。
- `available` 只代表一个固定、非破坏性 probe 成功，不代表设备、镜像、输入、构建或 Gate 通过。

状态为 `available`、`missing`、`failed` 或 `not_checked`；未运行的 Mac/iOS/GPU Gate 保持 `not_checked`。

## 文件责任图

- `package.json`：Node test/preflight 命令；无运行时第三方依赖。
- `tools/validation/device-console-preflight.mjs`：固定只读命令 allowlist、受限子进程、版本摘要、脱敏、报告写出和 CLI 参数。
- `tests/validation/device-console-preflight.test.mjs`：stub probe、safe report 路径和真实隔离子进程测试。
- `.gitignore`：仅忽略本机敏感运行结果 `evidence/local/`。
- `docs/validation/2026-11-19-foundation-results.md`：真实执行主机、状态和明确未验证项。
- `docs/adr/0001-foundation-gates.md`：架构 Gate 条件与证据状态。
- `evidence/local/`：仅本机报告，不跟踪、不分享原始输出。

后续独立子系统在证据 Gate 后再写逐文件计划，参照 `D:\Slate\docs\superpowers\plans\2026-11-19-device-console-roadmap.md`。

### Task 1：建立可复现的测试入口

**Files:**
- Create: `package.json`

- [ ] **Step 1: 添加纯 Node manifest**

```json
{
  "name": "device-console-validation",
  "private": true,
  "type": "module",
  "scripts": {
    "test:validation": "node --test tests/validation/*.test.mjs",
    "preflight": "node tools/validation/device-console-preflight.mjs"
  },
  "engines": {
    "node": ">=22"
  }
}
```

- [ ] **Step 2: 验证运行时**

Run:

```powershell
node --version
```

Expected: `v22` 或更高版本。若低于要求，停止测试任务并使用已存在的受支持运行时；不下载新运行时。

- [ ] **Step 3: 建立唯一提交后再单独提交 manifest**

该仓库尚无 commit，所以本轮不能运行提交命令。只有当 repo 有合法初始历史且本改动应进入该分支时，才执行：

```powershell
git add package.json
git commit -m "test: add device preflight entrypoint"
```

### Task 2：实现固定 allowlist 和脱敏摘要

**Files:**
- Create: `tests/validation/device-console-preflight.test.mjs`
- Create: `tools/validation/device-console-preflight.mjs`

- [ ] **Step 1: 写只读版本探测测试**

测试核心函数签名：

```js
import test from "node:test";
import assert from "node:assert/strict";
import {
  redact,
  summarizeProbe,
  probeHost
} from "../../tools/validation/device-console-preflight.mjs";

test("redacts the supplied home path and an explicit serial field", () => {
  assert.equal(
    redact("C:\\Users\\kai\\SDK serial=ZX1A123456", { home: "C:\\Users\\kai" }),
    "<HOME>\\SDK serial=<DEVICE>"
  );
});

test("keeps redaction from using an empty home path as a global replacement", () => {
  assert.equal(redact("unchanged", { home: "" }), "unchanged");
});

test("summarizes only allowlisted version results", () => {
  assert.deepEqual(
    summarizeProbe({
      id: "adb-version",
      code: 0,
      stdout: "Android Debug Bridge version 1.0.41\nVersion 35.0.2\n",
      stderr: ""
    }),
    {
      id: "adb-version",
      status: "available",
      summary: "版本信息可用",
      version: "Android Debug Bridge version 1.0.41; Version 35.0.2",
      errorCode: null
    }
  );
});

test("does not start ADB or infer media/device readiness from tool presence", async () => {
  const report = await probeHost({
    platform: "win32",
    run: async file => {
      assert.notEqual(file, "adb");
      return { code: 0, stdout: "version probe", stderr: "", timedOut: false };
    }
  });
  assert.equal(report.gates.windowsNativeMedia, "not_checked");
  assert.equal(report.gates.macOSIOSDeviceLoop, "not_checked");
});
```

- [ ] **Step 2: 证明测试先失败**

Run:

```powershell
npm run test:validation
```

Expected: FAIL，因为 `device-console-preflight.mjs` 不存在。

- [ ] **Step 3: 实现函数**

实现以下 API；probe 顺序固定并串行执行：

```js
export function redact(text, { home }) { /* home、邮箱与明确 serial 字段脱敏 */ }
export function summarizeProbe({ id, code, stdout, errorCode, timedOut }) {
  /* 固定状态、经审核的 version 字符串、错误码；永不回传 stderr */
}
export async function runCommand(file, args, options) {
  /* shell:false、windowsHide:true、ignore stdin、输出总字节上限 32768、5 秒 timeout */
}
export async function probeHost({ platform = process.platform, run = runCommand } = {}) {
  /* 返回 schemaVersion、时间、OS/架构、probe 列表、显式 not_checked gates */
}
```

Windows allowlist 仅包括 `adb version` 和 `java -version`；macOS 可以额外探测 `xcodebuild -version` 与 `xcrun --find simctl`。禁止运行 `adb devices`，因为 ADB 可能在 server 未运行时启动 daemon。禁止运行 `xcode-select -p`，因为 Xcode 路径属于用户本机信息；Simulator 设备/runtime 枚举不在环境预检中执行。`gradle` 的全局版本对使用项目 wrapper 没有判定意义，不探测。

`runCommand` 使用 Node `spawn` 的参数数组和 `shell:false`；分别限制 stdout/stderr 合计最多 32 KiB；超限/超时杀死且等待自有子进程 `close` 后才 resolve。运行子进程环境继承系统环境，但不得写到任何报告。spawn `ENOENT` 映射 missing；timeout/non-zero/输出上限映射 failed。

`summarizeProbe` 仅允许已知 probe id 写入必要 version 字段；各版本用专门的字段提取器，不得把整行工具输出加上正则替换后就写入报告。ADB 只探测 version，不报告设备是否连接。macOS 只保留 Xcode 和 Simulator 可执行文件版本号，不记录路径、设备列表或 UDID。原始 `stdout`/`stderr` 永不进入报告对象。

- [ ] **Step 4: 运行注入 stub 的测试**

Run:

```powershell
npm run test:validation
```

Expected: 所有四个测试通过，不调用外部命令，不需要设备。

- [ ] **Step 5: 在 repo 有初始历史后单独提交**

```powershell
git add tools/validation/device-console-preflight.mjs tests/validation/device-console-preflight.test.mjs package.json
git commit -m "feat: add read-only host preflight probes"
```

manifest 已提交时此处只 stage 两个源文件。不要在无初始提交的当前 repo 执行提交。

### Task 3：实测子进程输出上限、超时和缺失程序

**Files:**
- Modify: `tests/validation/device-console-preflight.test.mjs`
- Modify: `tools/validation/device-console-preflight.mjs`

- [ ] **Step 1: 通过已知绝对 Node 路径测试 spawn**

增加以下导入及测试，不使用 shell：

```js
import { execPath } from "node:process";
import { runCommand } from "../../tools/validation/device-console-preflight.mjs";

test("caps child output and waits for an output-limited child to close", async () => {
  const result = await runCommand(execPath, [
    "-e",
    "process.stdout.write('x'.repeat(10000))"
  ], { timeout: 2000, maxBuffer: 128 });
  assert.equal(result.errorCode, "OUTPUT_LIMIT");
  assert.ok(Buffer.byteLength(result.stdout) + Buffer.byteLength(result.stderr) <= 128);
});

test("reports timeout only after the owned child closes", async () => {
  const result = await runCommand(execPath, [
    "-e",
    "setInterval(() => {}, 1000)"
  ], { timeout: 50, maxBuffer: 128 });
  assert.equal(result.errorCode, "TIMEOUT");
  assert.equal(result.timedOut, true);
});

test("caps combined stdout and stderr then waits for the child to close", async () => {
  const result = await runCommand(execPath, [
    "-e",
    "process.stdout.write('x'.repeat(10000))"
  ], { timeout: 2000, maxBuffer: 128 });
  assert.equal(result.errorCode, "OUTPUT_LIMIT");
  assert.ok(Buffer.byteLength(result.stdout) + Buffer.byteLength(result.stderr) <= 128);
});

test("maps a nonexistent allowlisted executable to missing", async () => {
  const result = await runCommand("device-console-known-missing-command", ["--version"]);
  assert.equal(result.errorCode, "ENOENT");
});
```

- [ ] **Step 2: 运行新测试**

Run:

```powershell
node --test tests/validation/device-console-preflight.test.mjs
```

Expected: PASS；在所有 children close 后退出，无挂起子进程。

- [ ] **Step 3: 提交单独的子进程安全性**

```powershell
git add tools/validation/device-console-preflight.mjs tests/validation/device-console-preflight.test.mjs
git commit -m "test: verify preflight subprocess limits"
```

仅在已有明确初始历史时提交。

### Task 4：限制敏感机器报告写出

**Files:**
- Modify: `tools/validation/device-console-preflight.mjs`
- Modify: `tests/validation/device-console-preflight.test.mjs`
- Create or modify: `.gitignore`

- [ ] **Step 1: 使用唯一临时目录测试所有 output 路径**

`writeReport(report, outputPath, { root })` 只接受相对路径；基准 root 仅作测试注入。目标必须位于 `path.resolve(root, "evidence/local")` 下且不能是根目录。以 `path.relative(base, target)` 验证 containment；拒绝 traversal、绝对路径、空路径和 `evidence/local-evil` 前缀。仅允许 `.json` 扩展名；`writeFile` 用 `flag: "wx"` 拒绝覆盖。

测试一个合法 JSON 报告被新建；再测试相同路径第二次写入失败，拒绝 `../outside.json`、`evidence/local-evil/report.json`、`.env`、`C:\outside.json`。writer 仅新建 `evidence/local/` 中的 JSON 文件。测试运行结束，只删除由 `mkdtemp` 为本测试创建的唯一 temp root。

- [ ] **Step 2: 先运行失败测试**

Run:

```powershell
node --test tests/validation/device-console-preflight.test.mjs
```

Expected: 新增测试因 `writeReport` 未导出而 FAIL。

- [ ] **Step 3: 实现安全报告写出**

```js
export async function writeReport(report, outputPath, { root = process.cwd() } = {}) {
  const base = path.resolve(root, "evidence", "local");
  if (!outputPath || path.isAbsolute(outputPath)) {
    throw new Error("Report path must be relative to evidence/local/");
  }
  const target = path.resolve(root, outputPath);
  const relative = path.relative(base, target);
  if (!relative || relative === ".." || relative.startsWith(`..${path.sep}`) || path.isAbsolute(relative)) {
    throw new Error("Report path must be under evidence/local/");
  }
  if (path.extname(target).toLowerCase() !== ".json") {
    throw new Error("Report path must end in .json");
  }
  await mkdir(path.dirname(target), { recursive: true });
  await writeFile(target, `${JSON.stringify(report, null, 2)}\n`, {
    encoding: "utf8",
    flag: "wx"
  });
}
```

CLI 仅接受 `--output evidence/local/<name>.json`，`--` 后不接受 `--output=`、其他 flag、重复参数或额外参数；无 output 时把经过字段脱敏的 JSON 写 stdout。输出位置永不由用户环境变量隐式决定。

- [ ] **Step 4: 验证 CLI 用法和报告 writer**

Run:

```powershell
node --test tests/validation/device-console-preflight.test.mjs
node tools/validation/device-console-preflight.mjs --unexpected
```

Expected: 测试 PASS；非法 CLI 返回 exit code `2`，只在 stderr 写 Usage，stdout 无报告。

- [ ] **Step 5: 忽略私有运行结果**

`.gitignore` 只追加：

```gitignore
evidence/local/
```

若文件已存在则只追加此行，保留原条目。

- [ ] **Step 6: 提交代码和忽略规则**

```powershell
git add .gitignore tools/validation/device-console-preflight.mjs tests/validation/device-console-preflight.test.mjs
git commit -m "feat: secure local preflight report output"
```

仅在 repo 已有初始历史时提交。

### Task 5：真实 Windows 诊断与证据表

**Files:**
- Create or modify: `docs/validation/2026-11-19-foundation-results.md`
- Local only: `evidence/local/windows-<actual-date>.json`

- [ ] **Step 1: 创建不带假结果的记录模板**

模板必须含 host OS/build、架构、Node 主版本、脱敏 probe version、私有 evidence path 和“未验证 Gate”章节。Windows media、macOS/iOS device、产品镜像、输入、构建全部初始 `NOT_RUN`。投屏体验另列卡顿场景、源/接收/解码/呈现 FPS、帧间隔与丢帧时间线、设备/连接/分辨率、GPU/解码方式、并行负载、复现步骤及证据路径；FPS 仅观测，不填写固定目标或合格阈值。

- [ ] **Step 2: 运行纯自动化测试**

Run:

```powershell
npm run test:validation
```

Expected: 所有测试 PASS，未运行设备或系统诊断命令。

- [ ] **Step 3: 经人工审阅 allowlist 后生成 Windows 机器报告**

Run:

```powershell
New-Item -ItemType Directory -Force -Path evidence/local | Out-Null
npm run preflight -- --output evidence/local/windows-2026-11-19.json
```

执行日期若与文件名不同，使用当天日期。本阶段只查询工具版本，不查询 Android 真机列表；原始 serial 不得输出到屏幕或文件。

- [ ] **Step 4: 验证隐私与限定状态**

Run:

```powershell
Get-Content evidence/local/windows-2026-11-19.json
git status --short
```

Expected：报告只含 OS、CPU 架构、Node major、allowlist 版本摘要和 `not_checked` Gate；不含 hostname/user/path/device id/device listing/env/token。`git status` 不应列出 `evidence/local`。

- [ ] **Step 5: 仅分享经核对的摘要**

填写 OS 的准确版本/build、Node major、probe 状态和本机私有证据路径。版本必须能追溯到 report 字段；不得为修复 missing 而安装 SDK/驱动。产品媒体和 iOS 结果保留 `NOT_RUN`。

### Task 6：Gate 状态、基线和计划自查

**Files:**
- Create: `docs/validation/2026-11-19-foundation-results.md`
- Create: `docs/adr/0001-foundation-gates.md`
- Review: `D:\Slate\docs\superpowers\specs\2026-11-19-device-console-planning-baseline.md`
- Review: `D:\Slate\docs\superpowers\plans\2026-11-19-device-console-roadmap.md`

- [ ] **Step 1: 记录各 Gate 的可复现证据**

为 Windows 媒体、Windows ADB 共存、Windows 安装、macOS Android、iOS 真机、iOS Simulator、Mac 安装各列必需的直接观察和当前状态。未运行均为 `NOT_RUN`，不以 hello-world/static screenshot/mock 替代真实媒体/输入。

性能证据要求引用 `D:\Slate\docs\reviews\2026-11-19-mirroring-mcp-review.md` §2：动态/静态、连接、后台恢复和混合负载下的卡顿复现及分段诊断；不把 FPS/帧时间/延迟设成固定合格线。本阶段只建记录，不启动设备测量。MCP 两代 stdio 和 SDK/客户端互操作也标 `NOT_RUN`，由路线阶段 07 执行。

- [ ] **Step 2: 记录 Tauri 决策标准**

仅当已安装发行包证明 Windows 原生画面/坐标/焦点/DPI、ADB 共存，以及 Mac 必需设备路线可工作时，才能将 Tauri 冻结。未通过时在开始产品 GUI 实现前比较可行替代结构。设备、媒体和 iOS 要求不可静默裁掉。

- [ ] **Step 3: 检查规划覆盖和占位语**

对照规划基线每个必需工作流，确认路线 00 至 08 有对应阶段。检查本计划没有 TODO/TBD/“以后实现”含义的任务说明；明确列出的 `NOT_RUN` 和能力 Gate 是当前真实状态，不是占位实现。

Run:

```powershell
rg -n "TBD|TODO|later|implement later|appropriate error|write tests for" docs/superpowers/plans/2026-11-19-device-console-foundation.md
```

Expected：无匹配占位语。

- [ ] **Step 4: 提交分享安全的记录**

机器私有 JSON 仍在 ignore 的 `evidence/local/`，只提交经过脱敏且人工核实的摘要、模板和 Gate 状态。无 repo 初始 commit 时不得执行提交命令。

## 阶段验收

- Node 22+ 环境下 `npm run test:validation` 通过。
- 所有子进程 `shell:false`、allowlist、明确参数、输出总量上限，超时和输出过量时终止且等待自有进程退出。
- ADB 仅执行版本只读查询，不启动 server、不查询或上报设备连接状态；不接受原始 ADB 输出做试验夹具。
- 版本 probe 仅保留经过审核的版本；Mac 文件路径、Simulator UDID、设备列表不进入报告。
- `writeReport` 以 path.relative 限定 `evidence/local/`，`wx` 不覆盖现有证据。
- Windows 报告真实执行后可复核；Mac 无真实运行结果时保持 `NOT_RUN`。
- 没有安装 SDK/驱动、启动 ADB server、启停 AVD、运行项目脚本或构建项目 App。
