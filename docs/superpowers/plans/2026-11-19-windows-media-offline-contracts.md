# Windows Media Offline Contracts Implementation Plan

**Goal:** Deliver executable, device-independent media and input contracts while native build prerequisites are incomplete.

**Architecture:** Keep this experiment isolated under `experiments/windows-media/`. Node ES modules model decoded-frame ownership and displayed-video coordinates; they are an executable specification for a future native adapter, not a production video backend. No code here starts ADB, downloads dependencies, decodes video, or injects input.

**Tech Stack:** Existing Node.js >=22, ES modules, `node:test`, no third-party dependencies.

## Scope and authorization

The user authorized delegated implementation and asked normal development to continue without repeated confirmation. Existing product scope and Windows/Mac hardware Gates remain intact. Offline contracts may proceed while prerequisites are missing. Installing SDKs, accepting licenses, changing system settings, and operating real devices remain separate actions.

## Execution results (2026-11-19)

- Coordinates: 116 original cases plus 20 precision regressions. The regressions were observed RED (130 pass / 6 fail of 136) before the minimal fix, then GREEN (136/136). Independent review additionally checked both reported ratios, both orientations, neighboring representable black-bar and pixel-boundary values, and 590 exactly representable rational pixel boundaries.
- Frame mailbox: 5/5 lifecycle and ownership tests passed after observing RED before implementation.
- Combined `npm test`: 159/159 passed.
- Delegated reviews found and rechecked the coordinate precision defect, and independently reviewed progress/authorization wording. No outstanding review finding.
- Physical Android, official AVD, native decoder/presentation, device input, hardware DPI, packaging, macOS and iOS remain `NOT_RUN`.
- Upstream source retrieval for candidate scrcpy commit `a60891aea193d92e7e5c3942700eca63f9d19a5f` timed out across three bounded GitHub access paths. No source parser or compatibility claim was added; protocol work remains unresolved pending inspectable upstream source and matching artifacts.

## Task 1: Displayed-video coordinates

- Files: `experiments/windows-media/src/input/viewport.mjs`, `experiments/windows-media/tests/viewport.test.mjs`.
- Delegated TDD implementation and independent review completed, including RED/GREEN verification.
- Define point/viewport in CSS pixels and video dimensions in the current encoded orientation. Map only inside the contained video rectangle; reject black bars, invalid dimensions and stale layout generation.
- Verify boundaries, offsets, aspect ratios, portrait/landscape, scaling, and stale generations.
- Run `node --test experiments/windows-media/tests/viewport.test.mjs`.

## Task 2: Bounded decoded-frame ownership

- Files: `experiments/windows-media/src/media/latest-frame.mjs`, `experiments/windows-media/tests/latest-frame.test.mjs`.
- API: `new LatestFrameMailbox()`, `offer(frame)`, `take()`, `close()`. A frame has `release()`.
- Write and run assertions for empty take, newest-frame replacement with release of the superseded frame, ownership transfer on take, pending-frame release on close, and release of incoming frames after close.
- Only after observing missing behavior, implement one retained frame slot. Never apply this drop policy to encoded packets, which may contain codec dependencies.
- Test command: `node --test experiments/windows-media/tests/latest-frame.test.mjs`.

## Task 3: Run and review

- Add `test:media` and a combined `test` script without third-party dependencies.
- [x] Add experiment README with actual implementation scope, exact test command, hardware Gate `NOT_RUN` states, missing prerequisites, and references to both scenario matrices.
- [x] Independently review source/tests for resource ownership, coordinate validity, and false hardware-readiness claims.
- [x] Run the combined tests and check edited files for whitespace errors. Do not create commits in this repository without initial history.

## Upstream verification

Record a scrcpy tag and resolved commit only when obtained from upstream. Do not write a scrcpy parser, claim protocol compatibility, or select a production release based only on tag resolution or reference documents; inspect the source and verify client/server artifacts first. Network timeouts leave this prerequisite unresolved, not implicitly passed.
