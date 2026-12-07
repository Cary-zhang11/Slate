# Local AVD ADB Authorization Implementation Plan

**Goal:** Avoid a hidden ADB confirmation dialog for AVDs launched by Slate, and show the actual authorization state when a device is still blocked.

**Architecture:** Only the SDK emulator launch owned by Slate receives the SDK's local developer option, and only if the executable advertises support. Keep Quick Boot, the existing console port selection, device identity checks and native/Web screen mirroring untouched. An already running instance is never modified. Do not grant Android app permissions, root the guest, or change the global ADB server.

**Tech Stack:** Android SDK Emulator, Rust/Tauri, TypeScript/React.

1. Extend `apps/desktop/src-tauri/src/avd_embedded_offline_tests.rs` to assert the exact SDK arguments for supported and legacy emulators. Extend `tests/validation/avd-embedded-selection.test.mjs` to distinguish an unauthorized AVD from a booting one without allowing an unrelated device to affect the launch watch. Run both targeted suites before implementation.
2. Add the capability probe and launch argument in `apps/desktop/src-tauri/src/avd_manager.rs`. Report the `unauthorized` observation and show a distinct status and recovery hint in the existing `DeviceList.tsx` rows.
3. Re-run targeted and full automated tests, review the changes, and build the Windows executable without touching the user's currently running simulator or physical device.
