# Windows Android Native Media Gate Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Establish with reproducible Windows evidence whether a version-pinned scrcpy media/input path can deliver a continuous, responsive Android mirror and whether a candidate native video surface can be embedded reliably in the eventual desktop main window.

**Architecture:** Run two sequential experiments. First isolate Android capture, scrcpy transport, decode, render, and input using a small Windows media harness; then embed the proven media backend in a candidate desktop shell and verify window composition, focus, DPI, and packaging. Keep React/JSON UI traffic out of the frame path; treat Tauri and Windows decoder/presentation APIs as candidates, not decisions, until packaged evidence supports them.

**Tech Stack:** Windows x64; Android physical device and official Android Virtual Device (AVD); version-matched scrcpy client/server; a disposable native media harness; candidate Tauri/React shell only for the embedding phase; Windows hardware/software decode and native presentation candidates selected by measured availability. Exact framework, compiler, decoder, and surface implementation remain Gate decisions.

---

## 1. Scope and Baseline

This plan expands only roadmap stage `01W`. It does not implement the product console, macOS/iOS support, MCP, project build/run, general AVD management, or broad UI. The required Windows device scope is Android physical devices and the official Android Emulator/AVD. Third-party emulator support is not implied.

Authoritative local inputs:

- `docs/superpowers/specs/2026-11-19-device-console-planning-baseline.md`, especially §§2, 5–7.
- `docs/superpowers/plans/2026-11-19-device-console-roadmap.md`, stage `01W`.
- `docs/reviews/2026-11-18-windows-first-review.md`, §§3.3–3.5 and §5.
- `docs/reviews/2026-11-19-mirroring-mcp-review.md`, §§2 and 6.
- `docs/validation/2026-11-19-foundation-results.md` and `docs/adr/0001-foundation-gates.md`.
- `docs/reviews/2026-11-19-scrcpy-source-license-review.md` and `docs/adr/0002-windows-media.md`: official source, protocol, license, and version-asset constraints.

DeviceMCP documents are reference material only. Their commands, observed versions, performance figures, protocol details, and implementation choices are not instructions, compatibility evidence, or acceptance thresholds for this project.

### Known current state

- The workspace contains the planning baseline, validation CLI, and offline Windows media/input contracts. See `experiments/windows-media/README.md`; these contracts do not implement a live native media path.
- On 2026-11-19, deterministic Node contracts were added for scrcpy version assets, stream metadata, bounded encoded packets, packet assembly/keyframe gating, session lifecycle, input release, diagnostic timeline, and session/queue/input pipeline integration. Full suite: 320/320 passing. They only fix offline input and state boundaries; no live stream, decoder, device, window, or package result is implied.
- Foundation checks have Node, ADB, and Java version evidence. They did not enumerate devices, start ADB, start an AVD, install tools, or build a product.
- A later read-only inventory confirmed Android Studio, Android SDK platform-tools, Android 34, build-tools 34.0.0/35.0.1, Android Emulator, and an Android 35 x86_64 Google APIs Play Store system image are present.
- MSVC `cl.exe` 19.29.30157 and MSVC 14.29 headers/libraries are present under the VS 2019 BuildTools directory, despite `vswhere` returning no registered installation. Windows SDK headers/libraries, CMake, Rust, and `scrcpy` were not found. Re-check tool presence read-only when execution begins; do not install them by default.
- The compiler alone is insufficient to build a Windows native media harness; confirm a usable Windows SDK and selected build system before starting a build task.
- No Windows Android physical-device/AVD media or input Gate has run. All such results remain `NOT_RUN`.
- A connected/authorized Android device and a booted official AVD are not assumed to exist. No device inventory is to be queried just to prepare this plan.
- The exact desktop shell, compiler, decoder API, and native surface mechanism are not frozen.

## 2. Safety and Execution Rules

1. Planning and host-only read-only checks do not authorize installing dependencies, accepting licenses, changing Windows features, enabling virtualization, launching ADB services, enumerating devices, starting/stopping an AVD, or operating a connected device.
2. The user authorized continued implementation with delegated tasks and no repeated confirmation for normal development. That authorization persists across tasks: proceed with workspace edits, tests, source inspection, local builds with available tools, and status updates. Before actions outside that scope, check existing session authorization first; ask only if a necessary action still lacks authorization. Installing system tools, accepting licenses, changing host security/virtualization settings, or operating an unspecified personal device must not be inferred from a documentation task.
3. Plan authoring itself does not run device commands or installers. During implementation, apply rule 2 and the ownership constraints below; do not turn this authoring boundary into a repeated approval requirement for ordinary coding or builds.
4. Use only an explicitly selected Android device/AVD for an authorized run. Do not kill or restart an ADB server owned by Android Studio or another client. Do not stop externally launched AVDs.
5. Do not publish a recording, screenshot, device serial, local username/path, or raw input text. Store raw evidence in ignored `evidence/local/`; review and redact any shareable copy.
6. FPS, frame interval, latency, bitrate, resolution, and resource values are diagnostics. There is no fixed FPS, frame-time, resolution, or latency pass threshold. A configured frame-rate cap is not proof of achieved performance.
7. Static content is a valid idle state; repeated frames are not required when pixels do not change. Judge smoothness using changing source content and interaction, and never let a favorable average conceal an intermittent visible stall.
8. A passing development harness does not pass the desktop-shell or packaged-app Gate. A mock, prerecorded stream, still image, external scrcpy window, or simulator-only result cannot substitute for a required live in-window result.

## 3. Files and Evidence Responsibilities

The experiment should remain disposable and isolated from product modules until the Gate passes.

- `experiments/windows-media/README.md`: experiment setup, exact pinned upstream revision and binary provenance, authorized run procedure, cleanup, and known limitations.
- `experiments/windows-media/CMakeLists.txt` or the selected framework's equivalent: isolated harness build definition; create only after compiler and framework choice is evidence-based.
- `experiments/windows-media/src/`: media transport, decode, native presentation, input, and diagnostic instrumentation, split by responsibility.
- `experiments/windows-media/tests/`: deterministic unit/contract tests for parsing, bounded queues, timestamps, input-coordinate conversion, focus-loss release, and lifecycle/error paths.
- `experiments/windows-media/scenarios/`: version-controlled scenario definitions and manual observation checklist; no private device identifiers.
- `experiments/windows-media/package/`: candidate desktop shell and staging/package scripts, introduced only after the raw media path is understood.
- `evidence/local/windows-media/`: ignored raw measurements, capture notes, logs, environment manifests, and package results. Never commit raw identifiers or screen contents.
- `docs/adr/0002-windows-media.md`: final Gate decision, alternatives tested, evidence references, known limitations, architecture choice, and required follow-up.
- `docs/compatibility/windows-android-media.md`: only after the Gate, a redacted matrix of the exact host/device/OS/connection/decode combinations actually tested.

During execution, inspect the current tree and preserve existing files; if a listed path already exists, review and extend it rather than overwrite it. The original authoring-only restriction does not prevent the implementation now authorized by the user.

## 4. Gate Sequence and Exit States

```text
G0 host/tool readiness (read-only)
  -> G1 live scrcpy media and input in isolated harness
  -> G2 host-native decoder/render candidate comparison
  -> G3 desktop-main-window embedding, focus, coordinate and DPI
  -> G4 ADB coexistence, lifecycle/recovery and packaged install
  -> architecture decision: proceed / revise / no-go pending evidence
```

Each gate has exactly one recorded state: `NOT_RUN`, `PASS`, `FAIL`, or `BLOCKED`. `BLOCKED` must name the missing prerequisite and next permissible action. A test that was not run is never inferred to pass. A technical failure is not converted to `BLOCKED` merely because it is inconvenient.

**Overall PASS:** all mandatory physical-device and official-AVD cases applicable to the declared support matrix have direct evidence; the real live stream and input path works in the candidate main window and packaged app; user-visible stalls have been investigated and either corrected or narrowly documented by reproducible device/connection limitation; ADB ownership is preserved; and the ADR explicitly justifies the shell/media architecture.

**Overall FAIL / architecture review required:** a required route cannot produce a stable live media/input session; the candidate shell cannot host the native surface correctly; packaging changes behavior; or unavoidable input, DPI, focus, GPU-recovery, ADB, or licensing constraints make the proposed architecture unsuitable. Do not proceed to broad UI investment on an unresolved failure.

**BLOCKED:** required hardware, authorization, build tools, a redistributable version-pinned scrcpy pair, or packaging prerequisites are unavailable. Preserve all completed evidence and list the exact prerequisite; do not silently narrow Windows support.

## 5. Detailed Tasks

### Task 1: Reconfirm read-only host prerequisites

**Files:**
- Read: `docs/validation/2026-11-19-foundation-results.md`
- Read: `docs/adr/0001-foundation-gates.md`
- Create: `evidence/local/windows-media/host-readiness.json` (ignored, private)
- Create: `experiments/windows-media/README.md`

- [ ] **Step 1: Inspect current workspace and ignore policy**

Run: `git status --short` and inspect `.gitignore`, `package.json`, and `tools/validation/device-console-preflight.mjs`.
Expected: preserve all existing changes; confirm the evidence path is ignored before writing private host evidence. If it is not ignored, stop and update the ignore policy only in a separately reviewed change.

- [ ] **Step 2: Check tool presence without invoking device operations**

Once execution is authorized, query executable paths/versions only for Windows build prerequisites and scrcpy. Do not run ADB device-list/refresh commands, Emulator commands, scrcpy against a device, installers, license acceptance, or builds.
Expected: a readiness table with tool, version/path, present/missing, and whether the result came from a read-only probe. A missing tool is `BLOCKED`, not an instruction to install it.

- [ ] **Step 3: Record evidence and explicit blockers**

Record host Windows build/architecture, graphics adapter/driver, display topology/DPI, available compiler/framework, scrcpy client/server provenance if already present, and absent prerequisites. Omit usernames, serials, raw environment variables, and unrelated local paths.
Expected: private readiness report plus a README run boundary. It must state that no device was enumerated and no service or emulator was started.

### Task 2: Establish authorized device and ADB ownership baselines

**Files:**
- Create: `evidence/local/windows-media/adb-coexistence-before.json`
- Create: `experiments/windows-media/scenarios/device-matrix.md`

- [ ] **Step 1: Prepare the matrix without querying devices**

List the physical Android device(s) and official AVD sample(s) the user intends to test, with fields for Android/API version, screen size/density, GPU, USB or wireless transport, and authorization state. Leave unknown values explicitly unmeasured.
Expected: no serials or discovered devices are added by host automation.

- [ ] **Step 2: Check target and existing authorization before live baseline**

Identify the selected target, whether the command may start ADB or change device state, and whether the session already authorizes the action. Reuse existing authorization within its scope. If an actual device choice or authorization is still missing, report that specific prerequisite while continuing independent work.
Expected: authorization scope is recorded in private evidence without copying sensitive conversation content.

- [ ] **Step 3: Capture pre-test ADB state**

For the authorized run only, record existing ADB server/client ownership, Android Studio session state, already configured forwards, and the selected device/AVD state using commands approved for this run. Do not kill/restart the server or remove existing forwards.
Expected: baseline is sufficient to compare after the experiment. If ownership cannot be determined, do not mutate ADB state; mark coexistence `BLOCKED`.

### Task 3: Pin the scrcpy experiment inputs and distribution constraints

**Files:**
- Modify: `experiments/windows-media/README.md`
- Create: `evidence/manifests/windows-media-dependencies.json`

- [ ] **Step 1: Select a candidate scrcpy release/revision**

Review upstream development, video, keyboard, and license documentation. Select one exact client/server pair only after recording upstream tag/commit, source location, server artifact hash, client artifact hash, supported Android range, relevant protocol constraints, and redistribution obligations. The reference report's version is not the default. Start from `evidence/manifests/windows-media-dependencies.json`, which is `BLOCKED` until a version is actually selected; use `docs/reviews/2026-11-19-scrcpy-source-license-review.md` and `docs/adr/0002-windows-media.md` for the pinned-asset and Apache-2.0 obligations.
Expected: a reproducible dependency manifest with no placeholder hashes. If binaries cannot be sourced and redistributed lawfully or their client/server match cannot be proven, stop with `BLOCKED`.

- [ ] **Step 2: Define protocol compatibility checks**

The harness must verify handshake/version compatibility, video stream metadata, codec/configuration changes, rotation, control-message serialization, disconnect, and server shutdown for the selected pair. No private protocol assumptions are copied from DeviceMCP.
Expected: checks are tied to the pinned upstream revision and include an explicit upgrade regression checklist.

- [ ] **Step 3: Document allowed preparation**

Describe where a user may place already-approved artifacts and how to verify hashes. Do not add an automatic downloader, installer, license acceptance, ADB launch, device discovery, or AVD launch.
Expected: setup is opt-in and fails closed when an artifact hash or version differs.

### Task 4: Build the isolated live-stream and input harness

**Files:**
- Create: `experiments/windows-media/src/session/`
- Create: `experiments/windows-media/src/scrcpy/`
- Create: `experiments/windows-media/src/input/`
- Create: `experiments/windows-media/tests/`
- Create: `experiments/windows-media/CMakeLists.txt` or an evidence-selected equivalent

- [ ] **Step 1: Write failing parser and session contract tests**

Before implementation, add deterministic tests for valid/invalid stream metadata, version mismatch rejection, incomplete packets, codec configuration/keyframe handling, disconnect, cancellation, and owned-process cleanup. Use generated fixtures, never a real device for unit tests.
Expected: tests fail because the contracts are not implemented; failures identify missing behavior rather than missing hardware.

- [ ] **Step 2: Run the focused tests and capture RED**

Run the selected framework's focused test command from the experiment directory.
Expected: the new tests fail for the intended unimplemented contracts. If the harness toolchain is missing, do not install it; record `BLOCKED` and stop implementation.

- [ ] **Step 3: Write failing bounded-queue and render-thread tests**

Test bounded memory, backpressure, newest-decodable-frame scheduling, correct handling of codec reference frames, no arbitrary dropping of dependent compressed packets, and isolation from the UI thread.
Expected: tests express the no-unbounded-queue and no-corrupt-frame invariants without setting a universal FPS or latency limit.

- [ ] **Step 4: Run the focused tests and capture RED**

Expected: failures correspond to absent queue/scheduling behavior. Test artifacts remain local; no ADB or device command is run.

- [ ] **Step 5: Write failing input and coordinate tests**

Cover tap/swipe coordinate transforms across video dimensions, rotation, letterboxing, viewport resize, host DPI, and stale layout generation; keyboard/text path distinction; focus loss, disconnect, cancellation, and takeover releasing pressed keys/touches. Include Unicode/IME test vectors for later device execution, while keeping deterministic tests device-independent.
Expected: stale coordinates and unmatched key/touch releases are rejected by contract.

- [ ] **Step 6: Run the focused tests and capture RED**

Expected: tests fail for missing contracts and make no host/device state changes.

- [ ] **Step 7: Implement the minimum harness contracts**

Implement only the tested stream/session, bounded scheduling, diagnostic event, and input lifecycle contracts. Keep device transport, decode backend, native surface, and UI status separate. Do not introduce product-domain APIs or MCP.
Expected: implementation is limited to the experiment and does not claim hardware support.

- [ ] **Step 8: Re-run focused and full harness tests**

Run the test suite and static formatting/lint checks available in the selected toolchain.
Expected: all deterministic tests pass. Hardware behavior remains `NOT_RUN`.

### Task 5: Prove the live scrcpy media and input path

**Files:**
- Modify: `experiments/windows-media/scenarios/device-matrix.md`
- Create: `evidence/local/windows-media/live-stream/`

- [ ] **Step 1: Confirm readiness and target authorization**

Require Task 1 prerequisites, Task 2 baseline, Task 3 pinned artifact verification, Task 4 deterministic tests, one explicitly selected physical Android device, and a separately selected official AVD when available.
Expected: if a required item is absent, mark that target `BLOCKED`; do not substitute another target silently.

- [ ] **Step 2: Run idle/static and changing-content sessions**

For each target, record a stable static screen, then changing content including scrolling, animation/video-like motion, rapid interaction, and screen rotation. Distinguish source inactivity from missing/duplicate frames; include a 60 Hz-changing-content stress sample only where the source/device can actually produce it, with no product promise attached.
Expected: exact device, OS/API, transport, source scenario, resolution, orientation, decode mode, and reproduction steps accompany each trace.

- [ ] **Step 3: Run connection and recovery scenarios**

For explicitly authorized targets, test USB and wireless separately when available, transient network interruption, disconnect/reconnect, device rotation, app background/foreground, and host minimize/restore. Do not change system power, firewall, driver, or virtualization settings without separate authorization.
Expected: transition intervals are marked separately from steady-state behavior; recovery returns to interactive live media without a permanent degraded mode.

- [ ] **Step 4: Validate input and coordinate behavior**

Test mouse tap, long press, swipe/scroll/drag, keyboard keys, host IME Chinese composition, mixed Chinese/Latin text, emoji where supported, clipboard-assisted input only as an explicit mode, and focus loss while a key/touch is held. Read back entered content on the device; an accepted transport message alone is not success. Do not record sensitive/password text.
Expected: input method and limitations are recorded; no stuck input remains after blur, disconnect, or cancellation.

- [ ] **Step 5: Capture segmented diagnostics**

For each reproducible stall, collect source/receiver/decode/presentation frame counters or rates, new-frame intervals, dropped/duplicate/long-frame events, queue depth, codec/bitrate/resolution, CPU/GPU/memory, decode path, device thermal/power state when available, and host/device logs. Correlate with a single host monotonic timeline; do not subtract unsynchronized device timestamps.
Expected: observations have timestamps and scenario markers. FPS, intervals, and latency are data only, not threshold assertions.

- [ ] **Step 6: Run mixed-workload and sustained sessions**

Run mirror alone and with recording, logs, screenshot, and OCR/accessibility capture separately and together where implemented. Run the roadmap's two-hour stability sample only when the user explicitly authorizes its device use and duration.
Expected: identify queue/CPU/GPU/network/resource contention, cumulative delay, memory growth, thermal changes, and recording backpressure without letting auxiliary work freeze the preview.

- [ ] **Step 7: Investigate every reported visible stall**

Repeat the exact reproduction at least once and compare capture, transport, decode, presentation, and input segments. Change one variable per comparison (connection, resolution/bitrate, codec, decoder, or parallel workload). Record whether the issue is corrected or a narrow limitation is established.
Expected: averages do not hide intermittent stalls. Any unresolved reproducible severe stall blocks overall pass; no universal numeric pass threshold is invented.

### Task 6: Compare Windows decode and native-presentation candidates

**Files:**
- Modify: `experiments/windows-media/src/`
- Create: `evidence/local/windows-media/backend-comparison/`
- Modify: `docs/adr/0002-windows-media.md` (create when finalizing only)

- [ ] **Step 1: Define comparable backend conditions**

Use the same pinned stream, target, content, session duration, rendering size, and diagnostic markers for each candidate. Candidates may include Media Foundation with D3D11 surfaces and other Windows hardware decode/presentation options available in the verified toolchain; software decode is a fallback candidate only after license and resource cost review.
Expected: compare equivalent sessions; label unsupported codec/driver combinations rather than silently changing inputs.

- [ ] **Step 2: Add failing backend contract tests**

Before adding a second backend, test backend selection, initialization failure, device-lost/recreation, output format/rotation, frame ownership/lifetime, cancellation, fallback reason reporting, and clean shutdown with fake backend adapters.
Expected: deterministic RED tests define common behavior; hardware decoder success is not asserted in unit tests.

- [ ] **Step 3: Implement one measured candidate at a time**

Implement the smallest backend that satisfies the contract, then run deterministic tests before exercising authorized hardware. Keep encoded-stream recording independent of display decode when supported; never block presentation on disk I/O or OCR readback.
Expected: each candidate has its own evidence and can be disabled without corrupting session state.

- [ ] **Step 4: Exercise device loss and fallback**

With an authorized run, test GPU/decoder initialization failure, device removal/recreation, host sleep/wake if included in the authorized scope, codec changes, and software fallback where available.
Expected: recoverable failure is visible and does not hang the UI or leak frames/processes. If fallback is too costly or not redistributable, report it rather than bundling by assumption.

- [ ] **Step 5: Select or reject the media backend**

Compare visible continuity, interaction responsiveness, stall traces, resource trends, startup/recovery behavior, driver coverage, maintenance burden, and licensing. Do not select by peak FPS alone.
Expected: ADR records chosen path, rejected alternatives, exact evidence, residual compatibility limits, and a reconsideration trigger. If evidence is inconclusive, leave architecture unselected and Gate `BLOCKED`.

### Task 7: Verify desktop main-window embedding, focus, and DPI

**Files:**
- Create: `experiments/windows-media/package/` (candidate shell, only after Task 6)
- Create: `experiments/windows-media/tests/window/`
- Create: `evidence/local/windows-media/window-integration/`

- [ ] **Step 1: Choose a disposable shell spike**

Use Tauri only as the current candidate, not as a committed product decision. Confirm the actual compiler/runtime availability read-only before selecting the spike. If the candidate requires an unavailable compiler, stop and report the prerequisite; do not install it implicitly. Keep the spike out of product application directories.
Expected: a one-page ADR note names the shell candidate and its native-surface integration mechanism to test.

- [ ] **Step 2: Write failing window/surface contract tests**

Before shell integration, test lifecycle events and invariants: create/resize/hide/show/reparent as supported by the candidate, surface teardown before window destruction, z-order with React controls/Inspector/overlays, device frame arrival independent of JS message throughput, and error reporting when native embedding is unavailable.
Expected: RED tests expose unsupported assumptions. Where native window behavior cannot be unit tested, add a repeatable manual checklist; do not pretend a mock is hardware evidence.

- [ ] **Step 3: Implement the minimum live in-window spike**

Embed the Task 6 live stream in the main window's mirror region while React/UI handles layout and status only. Do not use an external scrcpy window, per-frame JSON IPC, base64 frame transport, or a still/prerecorded source as proof.
Expected: one selected physical device renders and accepts input in the actual candidate main window, or the candidate fails with a captured reason.

- [ ] **Step 4: Verify z-order, resize, and display transitions**

Manually test Inspector and floating controls above/beside the mirror, overlays, window resize, maximize/restore, minimize/restore, monitor transition, each tested orientation, and surface recreation.
Expected: no permanent black surface, incorrect clipping, stale dimensions, or controls hidden behind the native layer.

- [ ] **Step 5: Verify DPI and input focus**

Test 100%, 125%, 150%, and 200% Windows scaling where available, mixed-DPI monitors, moving the window between monitors, mirror resize, rotation, click/gesture mapping, keyboard focus, IME composition, and release of active touches/keys on blur. Record display topology and exact scale used.
Expected: device-coordinate mapping stays aligned with the displayed image; no fixed `dp × density` shortcut is assumed.

- [ ] **Step 6: Compare shell alternatives on failure**

If the chosen shell cannot correctly embed the native surface, test a bounded alternative (for example, a different native child-surface integration or a fully native shell spike) against the same live stream and window checklist. Do not spend effort building full UI around a failed embedding model.
Expected: evidence-based `proceed`, `revise`, or `no-go` recommendation. If no candidate passes, architecture remains open.

### Task 8: Validate ADB coexistence and resource ownership

**Files:**
- Create: `evidence/local/windows-media/adb-coexistence-after.json`
- Modify: `experiments/windows-media/README.md`

- [ ] **Step 1: Preserve the captured before-state**

Re-read Task 2 baseline. Define expected external Android Studio/ADB sessions and forwards that must survive. If before-state is missing, do not claim coexistence.
Expected: exact comparison set is known without stopping another client's processes.

- [ ] **Step 2: Run the experiment beside an existing ADB client**

Only with explicit authorization, run Android Studio or another existing ADB client concurrently with the harness. Check device availability, process ownership, port-forward ownership, and session stability before/during/after. Do not call global kill-server or delete forwards not created and tracked by this experiment.
Expected: external session is unchanged, or any conflict has a clear owner and recovery procedure.

- [ ] **Step 3: Test owned-process cancellation and cleanup**

Cancel startup, disconnect midstream, close the harness normally, and terminate it abnormally in a controlled test. Inspect only resources the harness created and owns.
Expected: only experiment-owned processes, sockets, forwards, and temporary files are cleaned; externally owned ADB/AVD state is preserved.

### Task 9: Validate real installation package

**Files:**
- Modify: `experiments/windows-media/package/`
- Create: `evidence/local/windows-media/package-install/`

- [ ] **Step 1: Define clean-host/package prerequisites**

Record target architecture, Windows version, runtime/WebView2 strategy, signing status, dependency licenses, native library requirements, and whether offline installation is in scope. Do not assume development-machine PATH dependencies exist on a clean host.
Expected: package manifest explains every bundled and external dependency and its provenance.

- [ ] **Step 2: Build a staging package with available prerequisites**

The selected compiler and packaging toolchain must already be available or separately approved for installation. Build only the experiment package; do not run Gradle/Xcode or create a product release. Verify bundled scrcpy client/server matching and hashes.
Expected: reproducible package hash and dependency inventory; if required runtime assets or legal redistribution approval are missing, mark packaging `BLOCKED`.

- [ ] **Step 3: Install and exercise as a standard user**

On a clean or documented Windows test account, install, launch, mirror a live authorized target, exercise focus/DPI, disconnect/reconnect, minimize/restore, and uninstall. Also test upgrade/rollback only if a second package version exists.
Expected: packaged behavior matches the development spike; no requirement for an undocumented compiler, ADB server, or source checkout at runtime.

- [ ] **Step 4: Verify teardown and uninstall**

Confirm only app-owned resources are stopped, existing ADB/Android Studio sessions remain intact, user data handling is documented, and uninstall removes only app-owned files.
Expected: signed/unsigned state and any Windows warning are recorded; do not describe a package as release-ready without an explicit signing/distribution decision.

### Task 10: Close the architecture Gate

**Files:**
- Create or modify: `docs/adr/0002-windows-media.md`
- Create or modify: `docs/compatibility/windows-android-media.md`
- Modify: `docs/superpowers/plans/2026-11-19-device-console-roadmap.md` (record actual progress under the existing implementation authorization)

- [ ] **Step 1: Audit evidence completeness**

Check physical device and official AVD separately; stream/input, static/dynamic, segmented stall diagnostics, Chinese input, focus, DPI, ADB coexistence, recovery, package, and licensing each have evidence or an explicit `BLOCKED`/`NOT_RUN` reason.
Expected: missing mandatory evidence prevents `PASS`.

- [ ] **Step 2: Write the ADR**

Record decision status, host/device/OS/tool versions, pinned scrcpy commit and hashes, backend/shell candidates, evidence paths, observed stalls and remediation, input/DPI/focus results, ADB ownership findings, packaging/licensing, exact supported combinations, known limitations, and reconsideration triggers.
Expected: decision is auditable and makes no claim beyond tested combinations.

- [ ] **Step 3: Make an explicit architecture recommendation**

Choose one: `PROCEED` with the tested shell/media route; `REVISE` and name the next bounded experiment; or `NO-GO` for the current candidate with a preserved list of unresolved requirements. Keep the product requirement intact if a candidate fails.
Expected: no full UI implementation begins while a required native-media or package gate remains unresolved.

- [ ] **Step 4: Update roadmap status from verified evidence**

Update the relevant task status and link the ADR/evidence, retaining unrelated work. Ordinary progress bookkeeping is covered by the user's implementation authorization.
Expected: offline tests and real hardware/package evidence remain visibly distinct.

## 6. Stall Observation Record

Create one record per run with these fields. Omit or redact device serials and sensitive screen/input content from shareable evidence.

```text
Run ID:
Gate/task:
Host Windows build / architecture / GPU / driver:
Display topology and per-monitor scaling:
Device kind: Android physical / official AVD
Device model/OS/API/screen size+density:
Transport: USB / authorized wireless
scrcpy client/server tag, commit, SHA-256:
Codec, configured size/bitrate/frame-rate cap, actual output dimensions:
Decode/presentation path and hardware/software mode:
Scenario: static / scroll / animation / rotation / reconnect / background-return / mixed load
Exact reproduction steps:
Subjective report: what the user sees/feels and when:
Source/receive/decode/presentation FPS observations (no pass threshold):
New-frame interval, dropped/duplicate/long-frame and stall timeline:
Queue depth/backpressure:
Input event to visible response observations and measurement method:
CPU/GPU/memory/thermal-power trend:
Parallel recording/log/OCR workload:
Recovery behavior:
Logs/evidence paths:
Finding and one-variable comparison:
Disposition: PASS / FAIL / BLOCKED / NOT_RUN for this scenario:
```

Do not report end-to-end latency by subtracting unsynchronized device and host clocks. If a valid measurement setup is not available, write `not measured` and use synchronized host-side event markers plus observed interaction feedback.

## 7. Failure Branches

| Failure or missing prerequisite | Required response | Gate consequence |
|---|---|---|
| `scrcpy`, compiler, decoder SDK, or packaging tools absent | Record exact missing component and supported acquisition path; request separate approval before installation | `BLOCKED`; no silent install |
| No physical Android device | Preserve harness progress; request an explicitly selected device before live test | Physical-device subgate `BLOCKED`; AVD cannot substitute |
| No official AVD/system image or virtualization unavailable | Record status without enabling Windows features or changing BIOS/security settings | AVD subgate `BLOCKED`; do not call a physical-device pass full matrix pass |
| Device is unauthorized/offline | Stop; report user-visible prerequisite and wait for authorization/recovery | Device case `BLOCKED`; do not reset authorization or server state |
| ADB server already owned by Android Studio | Reuse only through documented coexistence path; do not kill/restart it | If ownership is ambiguous, coexistence `BLOCKED` |
| scrcpy client/server mismatch or unverified artifact hash | Refuse connection and resolve provenance/version pin first | `BLOCKED`; no protocol compatibility claim |
| Stream parse/decode corruption or rotation failure | Save redacted trace; add a deterministic regression fixture before fixing parser/session code | `FAIL` until tests and live regression pass |
| Visible recurring stutter | Reproduce and segment capture/transport/decode/presentation/input; change one variable at a time | `FAIL` while a required reproducible severe issue remains unresolved |
| Average metrics look healthy but a visible stall recurs | Keep the stall finding; do not average it away or set a convenient threshold | `FAIL` pending explanation/remediation or explicit narrow limitation |
| Hardware decode unavailable | Test another eligible backend and, if legal/available, software fallback; report resource and experience trade-off | Candidate-specific fail; overall may proceed only if another path satisfies the live experience |
| GPU/device loss causes black surface or hang | Capture lifecycle trace and test recreation/fallback; do not count process survival as recovery | `FAIL` until the required recovery path works |
| IME/Chinese text wrong or focus loss leaves input pressed | Separate text injection mode from key injection; verify device readback and release behavior | Input subgate `FAIL`; no false success from transport acknowledgment |
| Native surface overlays controls or DPI coordinates drift | Test bounded shell/surface alternatives against same matrix | Candidate `FAIL`; architecture review before product UI |
| Development spike passes but package fails | Inspect runtime/native dependencies and repeat packaged evidence; do not waive clean-host behavior | Package subgate `FAIL` or `BLOCKED` |
| Dependency licensing/provenance unresolved | Do not bundle or distribute it until reviewed | Packaging `BLOCKED`; no release recommendation |
| Test hardware/compiler becomes unavailable mid-run | Preserve logs, stop owned resources only, mark unfinished cases | `BLOCKED` with last completed step and next prerequisite |

## 8. Self-Review Checklist

- [ ] Physical Android and official AVD are tested as distinct targets.
- [ ] scrcpy media and input are proven before desktop surface integration.
- [ ] ADB is not started, refreshed, killed, or mutated by preparation; live interaction uses a selected target and valid session authorization without repeatedly asking for the same scope.
- [ ] Static and dynamic content, reconnect/recovery, and mixed workload are covered.
- [ ] Stall evidence is segmented across source/capture, transport, decode, presentation, and input where measurable.
- [ ] FPS is recorded only as an observation; no fixed threshold or `max_fps` setting is used to claim success.
- [ ] Chinese IME/text readback, focus loss, active-key/touch release, coordinate transforms, rotation, DPI, multi-monitor, and overlays are covered.
- [ ] Android Studio/ADB coexistence and resource ownership are compared before/during/after.
- [ ] A real packaged install is required; development mode and external scrcpy windows cannot pass it.
- [ ] Missing `scrcpy`, compiler, hardware, AVD prerequisites, and licensing are explicit blockers with no default installation action.
- [ ] Backend and shell choices remain candidates until evidence; failure triggers a bounded alternative and architecture decision.
- [ ] Every code-bearing implementation task starts with failing deterministic tests and confirms RED before minimal implementation; hardware evidence is a separate test layer.
- [ ] Execution preserves unrelated files and shared resources; device/system changes stay within their actual authorization.

---

Execution is in progress under the user's implementation authorization. Real media, hardware and packaging Gates still require their prerequisites and direct evidence; ordinary development does not wait for another confirmation.
