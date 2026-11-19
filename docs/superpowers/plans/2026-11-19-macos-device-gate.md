# macOS Android and iOS Feasibility Gate

**Goal:** Determine, on a real Mac, whether the required Android and iOS device routes can support the product's media, input, perception, lifecycle, and distribution requirements before freezing the desktop architecture.

**Status:** Planning only. No Mac, device, Simulator, Xcode tool, or product implementation has been tested by this plan.

## Scope

The Gate covers macOS Android physical devices and official Android AVDs, plus iPhone/iPad physical devices and iPhone/iPad Simulators. These are separate targets with separate evidence. Windows results cannot substitute for any macOS or iOS result.

DeviceMCP documents are reference material only. Their reverse-engineered routes, private protocol assumptions, commands, versions, and performance figures are not implementation instructions or compatibility evidence. Any public or private dependency considered here must be independently identified, version-pinned, tested, and reviewed for redistribution terms.

The product goal is a continuous, responsive mirror without noticeable reproducible stutter. FPS, frame intervals, latency, bitrate, resolution, and resource readings are observations for diagnosis; none is a fixed pass threshold.

The user authorized continued delegated implementation without repeated confirmation for normal development. Workspace code, tests, source inspection, local builds with available tools, and progress records proceed under that authorization. Reuse existing authorization within its scope; only ask when a necessary device/system action still lacks authorization or a target choice. This document alone does not supply a Mac, select a personal device, accept licenses, or authorize system/security changes.

## Gate States

Each target and capability is recorded as `NOT_RUN`, `PASS`, `FAIL`, or `BLOCKED`, with evidence location and tested versions. `BLOCKED` names the missing machine, hardware, permission, dependency, or approval and its next permissible action. Do not convert missing evidence into a pass or silently reduce the required platform matrix.

The overall Gate cannot pass unless Android physical/AVD, iOS physical, and iOS Simulator have each received their applicable direct tests. A successful screenshot, mock, static image, Android test, or Windows test does not establish a live iOS media/input path.

## Required Environment

- A real Mac with its model/architecture and macOS version recorded.
- An installed Xcode and command line toolchain whose versions can be recorded without changing selection or accepting licenses.
- An Android SDK/ADB and official AVD configuration for Android cases.
- Explicitly selected and authorized Android and iOS physical devices for physical-device cases.
- Required iOS Simulator runtimes already present or separately approved for installation.
- A reviewed, version-pinned set of clients, servers, and helper components with provenance, hashes, and license/distribution status.

Do not install missing prerequisites as part of this Gate plan. Missing prerequisites leave the affected case `BLOCKED`.

## Sequence

### M0: Read-only host readiness

- Record macOS version/build, architecture, Xcode version, and only reviewed tool version summaries.
- Record whether required SDK components and Simulator runtimes are present without enumerating private device identifiers.
- Do not use ADB commands that may start a server. Do not launch Xcode projects, AVDs, or Simulators.
- Mark each target's readiness and missing prerequisites.

**Exit:** A reviewed readiness record exists, or affected cases are `BLOCKED`.

### M1: Android on macOS

Run separately for an authorized Android physical device and an official AVD:

- Establish and record the pre-test ADB/Android Studio ownership state before any command that can contact devices.
- Verify the version-pinned live media and input route, including connection, disconnect, reconnect, rotation, and background/foreground recovery.
- Exercise static, changing, scrolling, animation, input, and mixed recording/log/perception scenarios.
- Record source, receive, decode, and presentation observations; frame intervals, drops/repeats, queue behavior, resource trends, decode mode, device/OS/API, resolution, orientation, and connection type.
- Verify input coordinates and focus behavior, including text/IME limitations and readback where authorized.
- Preserve unrelated ADB clients and forwards. Do not kill or restart shared services or stop externally owned emulators.

**Exit:** The physical-device and AVD findings are recorded independently. A result for one cannot pass the other.

### M2: iOS physical device

- Record device model, iOS version, trust and Developer Mode state, pairing state, and any DDI or other required runtime status, using approved evidence handling.
- Verify discovery, authorized session establishment, app deployment where permitted, live media, input, lifecycle recovery, and supported perception.
- Record each permission or platform restriction with its observed cause and user-actionable recovery; do not infer undocumented private APIs from DeviceMCP.
- If native accessibility is unavailable, test OCR only as a separately identified fallback and report source, limits, and freshness.
- Record distribution, signing, and entitlement requirements for every required helper.

**Exit:** Each capability is independently `PASS`, `FAIL`, `BLOCKED`, or `NOT_RUN`; successful pairing alone does not pass media/input.

### M3: iOS Simulator

- Record the exact installed runtime and Simulator model/type.
- Verify the Simulator lifecycle route separately: identify, boot, deploy, mirror, input, perception, stop/recovery, and ownership behavior.
- Test orientation, coordinate mapping, application lifecycle, and the same stutter scenarios used for the physical-device case where applicable.
- Do not treat Simulator success as physical iOS device success.

**Exit:** Simulator lifecycle and live media/input evidence is complete, or the case remains explicitly blocked/unrun.

### M4: Native desktop surface and packaging

Only after direct media/input routes are understood:

- Compare candidate macOS decode/presentation and desktop-surface approaches with a real live stream in the candidate main window.
- Verify overlays, focus, resizing, display scaling, orientation changes, sleep/wake, GPU/surface recreation, and teardown.
- Verify that media frames do not flow through React/JSON IPC and are not represented by screenshot polling.
- Build and exercise a real packaged experiment only when the required toolchain is already available or separately approved. Record signing/notarization and every bundled component's provenance and license.

**Exit:** A development-only pass is not a packaged-app pass. Packaging failure remains a failing or blocked Gate.

### M5: Decision record

Create an ADR only after evidence review. It must record the tested host and target versions, exact dependency revisions/hashes, evidence references, observed stalls and remedies, capability limitations, permissions, distribution constraints, and alternatives.

Choose `PROCEED`, `REVISE`, or `NO-GO` for the tested candidate. A failed route triggers a bounded architecture experiment; it does not remove macOS Android, iOS physical, or Simulator from product requirements.

## Stutter Observation Record

For every run, record:

- Host model, macOS build, architecture, GPU, display, and power/thermal context when available.
- Target type (Android physical, Android AVD, iOS physical, or iOS Simulator), model/runtime, OS version, resolution, and orientation.
- Connection type and relevant permission/trust state.
- Exact pinned component versions, commits, hashes, and decode/presentation route.
- Scenario and reproduction steps, including the user's visible symptom.
- Source/receive/decode/presentation FPS observations, frame intervals, drops/repeats, queues, and stall timeline.
- Input action and observed response; measurement method and clock limitations.
- Parallel recording/log/perception load, resource trends, recovery behavior, and evidence path.
- Finding, one-variable comparison, and gate disposition.

Do not subtract timestamps from unsynchronized device and host clocks. If a defensible end-to-end measurement is unavailable, say `not measured`; retain synchronized host-side markers and observed user experience. Do not let an average hide a visible intermittent stall.

## Failure Handling

| Condition | Handling |
|---|---|
| No real Mac or relevant target | Leave that case `BLOCKED`; do not substitute Windows or mocks. |
| Xcode, SDK, runtime, or helper missing | Record the exact prerequisite; do not install or accept a license without separate approval. |
| Trust, Developer Mode, pairing, DDI, or permission prevents operation | Stop at the observed boundary and record the recovery needed; do not bypass security or reset device state. |
| ADB or Simulator ownership is ambiguous | Do not terminate or mutate it; mark coexistence/lifecycle `BLOCKED`. |
| Media/input path only works through screenshots or an external window | It does not pass the live in-window media Gate. |
| Recurring visible stutter, black surface, stale coordinates, stuck input, or broken recovery | Record and reproduce; mark the affected capability `FAIL` until resolved or narrowly documented as unsupported for that exact combination. |
| Private API or dependency provenance is unclear | Do not rely on it for a pass or distribute it; mark the dependent route `BLOCKED`. |
| OCR is used as fallback | Label it as OCR, preserve limitations and freshness, and do not claim native accessibility support. |

## Completion Checklist

- [ ] Android physical device and official AVD have separate direct results.
- [ ] iOS physical device and iOS Simulator have separate direct results.
- [ ] Media, input, perception, permission, lifecycle, and distribution are not conflated into one readiness flag.
- [ ] Stutter scenarios and segmented diagnostics are recorded without a fixed FPS/frame-time/latency threshold.
- [ ] No DeviceMCP reverse-engineered protocol or claim is treated as verified implementation evidence.
- [ ] Missing hardware and prerequisites remain `BLOCKED` or `NOT_RUN`.
- [ ] No installation, license acceptance, device mutation, signing, or system configuration change occurred without its own explicit authorization.
