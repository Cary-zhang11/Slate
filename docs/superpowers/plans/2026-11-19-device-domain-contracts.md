# Device Domain Offline Contracts Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Define and verify a platform-neutral device snapshot contract that keeps device identity, connection endpoints, and capability readiness distinct.

**Architecture:** Add a disposable, dependency-free Node contract experiment, isolated from product crates and all host/device APIs. Normalize snapshots at the boundary, reject ambiguous identities and malformed capability states, and publish immutable normalized values. This does not freeze the Rust product architecture or prove any adapter works.

**Tech Stack:** Node.js >=22, ES modules, `node:test`.

---

## Scope and boundaries

The product baseline requires stable `DeviceId`, separate `EndpointId`, independent capability state/reasons, and explicit `SessionId`; USB/wireless identity merging must be evidence-based. Rust, Cargo, CMake, and Windows SDK are not available in the current environment, so this bounded implementation is an executable contract, not production Rust code. It performs no ADB calls, device discovery, system changes, or dependency installation.

## Files

- `experiments/device-domain/src/snapshot.mjs`: pure validation, normalization, and immutable snapshot creation.
- `experiments/device-domain/tests/snapshot.test.mjs`: identity separation, validation, reason requirements, and immutability contracts.
- `experiments/device-domain/src/control-session.mjs`: offline lease, queue invalidation, execution ticket, and active-input release policy.
- `experiments/device-domain/tests/control-session.test.mjs`: takeover, stale/forged lease, mutation, deduplication, and release retry cases.
- `package.json`: include the offline domain tests in the combined test command.
- `docs/superpowers/plans/2026-11-19-device-domain-contracts.md`: execution record and contract scope.
- `docs/superpowers/plans/2026-11-19-control-lease-contracts.md`: focused execution plan and proof boundaries.
- `docs/superpowers/plans/2026-11-19-device-console-roadmap.md`: mark only the completed identity/capability subtask as an offline contract; keep production and device Gate work open.

## Task 1: Snapshot contract

- [x] Write tests for distinct device/endpoint IDs, multiple endpoints per device, unique IDs, valid platform/kind/transport/connection/capability enums, required reasons for unavailable/unsupported capabilities, and deep immutability.
- [x] Run the focused tests and observe failure because the module is absent.
- [x] Implement the smallest pure normalizer satisfying those tests.
- [x] Run focused tests: 12/12 pass. Combined suite: 171/171 pass.
- [x] Independently review that snapshots do not merge devices by model/serial heuristics and do not claim runtime readiness; review finding fixed and rechecked.

## Execution results (2026-11-19)

- Initial focused run failed because `src/snapshot.mjs` did not exist, as expected.
- The initial 10 contract tests passed after implementation.
- An extra adversarial test for the special `__proto__` capability name was observed failing, then passed after defining capability fields as data properties.
- Independent review found acceptance of inherited record fields. A focused test reproduced it RED; validation was updated to require own required fields on devices, endpoints, and capabilities, then the focused suite passed GREEN.
- Focused suite: 12/12 passed. Combined suite: 171/171 passed. Independent re-review found no remaining issue within scope.
- No ADB, device query, installation, or system modification was performed.
- This stage defines an offline contract only. Product Rust types, command/session state machines, MCP integration, and hardware discovery remain unimplemented.

## Deferred

Session policy, lease invalidation, pending-action invalidation, and active-input cleanup contracts are also implemented offline in `src/control-session.mjs`; the exact review findings and limits are in the control-lease plan. This does not prove Rust concurrency/IPC, native cancellation, operation idempotency, platform adapters, or real device input; roadmap stage 02 remains open.
