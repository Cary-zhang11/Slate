# Foundation Validation Results

## Execution Context

- Date: 2026-11-19
- Host OS/build: Windows, OS release `10.0.26200`
- Architecture: `x64`
- Node: v26.7.0 (major 26)
- ADB: `Android Debug Bridge version 1.0.41; Version 35.0.2`
- Java: `22`
- Private evidence report: `evidence/local/windows-2026-11-19.json` (git-ignored)
- Follow-up read-only readiness: Android Studio, Android SDK platform-tools, Android 34, build-tools 34.0.0/35.0.1, Emulator, and Android 35 x86_64 image are present.
- Follow-up read-only readiness: MSVC `cl.exe` 19.29.30157 exists; Windows SDK headers/libraries were not found in the checked default Windows Kits locations. CMake, `scrcpy`, Rust, and Xcode tools were not found on PATH; these probes do not prove absence from the entire machine.
- `vswhere` reports no registered Visual Studio installation; the compiler binary exists but the complete native build environment is not verified.

## Automated Validation

- `npm run test:validation`: PASS, 17 tests
- Final `npm run test:validation`: PASS, 18 tests
- CLI invalid-argument check: PASS, exit code 2; no probe ran
- `git diff --check`: PASS
- Private report path ignore check: PASS
- Host preflight: PASS for the two fixed version probes only
- `adb devices`, device connection/refresh, SDK installation, and project build: not run
- Emulator/AVD launch: not run
- Device or simulator commands: not run
- SDK, driver, dependency installation, and project build: not run

## Gates Not Run

| Gate | Status | Required evidence |
|---|---|---|
| Windows Android device and emulator media/input loop | `NOT_RUN` | Real-time media, interaction, reconnect, and recovery observations |
| Windows ADB coexistence | `NOT_RUN` | Device state before/during/after the app and competing ADB client checks |
| Windows packaged installation | `NOT_RUN` | Install, upgrade, launch, permissions, and uninstall on a clean host |
| macOS Android device and emulator loop | `NOT_RUN` | Real-device and emulator media/input observations |
| iOS physical device loop | `NOT_RUN` | Signed app/device connection and real media/input observations |
| iOS Simulator loop | `NOT_RUN` | Simulator launch, media/input observations, and lifecycle recovery |
| macOS packaged installation | `NOT_RUN` | Install, launch, permissions, update, and removal |
| Product image, input, and build | `NOT_RUN` | End-to-end product evidence; no mock or static screenshot substitute |
| MCP stdio generations and client interoperability | `NOT_RUN` | Protocol initialization, tool listing/calls, errors, and client matrix |

## Mirroring Stutter Evidence

No mirroring session was run. For each future reproduction, record:

- Scenario: static, dynamic, connection/reconnection, background/foreground recovery, or mixed workload
- Source, receiver, decoder, and presentation FPS as observations only
- Frame intervals, dropped-frame and stall timeline
- Device/emulator, connection type, resolution, and orientation
- GPU and decode path, concurrent workload, and thermal/power state when available
- Exact reproduction steps and evidence location

Do not treat FPS, frame time, or latency as a fixed pass threshold. Diagnose continuity and interaction responsiveness across the capture, transport, decode, presentation, and input path.
