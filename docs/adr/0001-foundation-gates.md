# ADR 0001: Foundation Evidence Gates

- Status: Accepted for the validation foundation only
- Date: 2026-11-19

## Decision

Use a dependency-free Node.js validation CLI for fixed, read-only host-tool probes and deterministic evidence structure. The CLI does not enumerate connected devices, start ADB services, install toolchains, build product projects, or claim media readiness.

Keep machine-specific reports under ignored `evidence/local/`. Reports contain only reviewed numeric version summaries, OS release, CPU architecture, Node major, probe states, and explicit unchecked gates. Raw command output, stderr, local paths, usernames, hostnames, device identifiers, and environment variables are not report fields.

## Gate Policy

- `available` means only that the specific fixed probe succeeded.
- Windows native media/input, ADB coexistence, and package installation require direct Windows evidence.
- macOS Android, iOS device, iOS Simulator, and package installation require direct macOS evidence.
- Mirroring quality is assessed through repeatable stutter scenarios and segmented timing observations. FPS and frame intervals are diagnostic observations, not fixed pass thresholds.
- MCP stdio and client interoperability remain unverified until the roadmap MCP stage runs its protocol and client matrix.
- Do not freeze Tauri until packaged Windows native media, coordinates/focus/DPI, ADB coexistence, and required macOS device routes pass their gates.

## Current Evidence

All device, media, packaging, product build, and MCP interoperability gates are `NOT_RUN`. See [foundation results](../validation/2026-11-19-foundation-results.md).
