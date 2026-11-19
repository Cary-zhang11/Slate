# Control Lease Offline Contracts Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Specify deterministic lease invalidation and active-input release when human control takes over a device session.

**Architecture:** Keep a pure offline session policy model under `experiments/device-domain/`. A lease has a monotonically increasing epoch; queued actions bind to that epoch and are rejected after takeover. Active key/touch tokens are tracked so takeover can emit one release per active token. No host IPC, timer, adapter, or device injection is included.

**Tech Stack:** Node.js >=22, ES modules, `node:test`.

---

## Files

- `experiments/device-domain/src/control-session.mjs`: lease ownership, queue invalidation, active-input release contract.
- `experiments/device-domain/tests/control-session.test.mjs`: stale lease, takeover, and release behavior.
- `package.json`: existing wildcard test command includes these tests.
- `docs/superpowers/plans/2026-11-19-control-lease-contracts.md`: execution record and limits.
- `docs/superpowers/plans/2026-11-19-device-console-roadmap.md`: distinguish completed offline session contract from Rust service/hardware implementation.

## Task 1: Lease takeover

- [x] Test initial human/agent lease acquisition, queueing, human takeover, stale lease rejection, invalidation of queued actions, and exactly-once release of held inputs.
- [x] Run focused tests and observe expected failure because the module is absent.
- [x] Implement the synchronous policy model; focused suite passes 17/17.
- [x] Independently review and fix exposed ticket/action mutation, in-flight invalidation, input identity, and non-JSON payload boundaries.
- [x] Re-run the combined suite: 188/188 pass; independent re-review confirmed the final two fixes.
- [x] Add an offline operation ledger contract for caller-scoped idempotency, parameter conflicts, and unknown results; verify the new tests RED before implementation and GREEN afterward.

## Execution results (2026-11-19)

- Initial run failed on the absent module, as intended.
- Focused implementation run exposed two additional gaps (queued action status and human-lease validation); both were fixed.
- Independent review found 3 actionable issues: mutable queue data exposure, in-flight ticket not invalidated on takeover, and field-order-dependent input deduplication. Added tests and observed all 3 fail before the minimal fixes.
- Follow-up review found mutable `Map` payloads bypassed `Object.freeze`; added a JSON-data-only clone and collection-rejection test, observed RED, then GREEN.
- Final review found array subclasses could bypass cloning, and completed/invalidated tickets retained payloads. Three regressions reproduced RED; minimum changes reject subclasses without calling overridden `map` and clear retained action references. Focused tests then passed 17/17, including separate-process forced-GC checks retaining the tickets.
- Combined suite: 188/188 pass. Independent re-review confirmed the final two findings closed; no outstanding finding within the reviewed scope.
- The model invalidates a ticket and hides its action after takeover. It cannot cancel native work that has already begun or prove device-side key/touch release.
- Operation IDs are scoped to caller grant IDs and bind to a canonical JSON parameter representation. Identical in-flight or completed requests share one result; changed parameters are rejected; thrown execution results become cached `unknown-result` and are not replayed. This in-memory experiment does not provide a cryptographic digest, persistence across process restarts, grant authentication, timeout/cancel arbitration, or device-side exactly-once delivery.

## Limits

This policy model does not prove concurrent-process locking, IPC authentication, cryptographic action parameter hashing, cancellation races, cancellation of native work already in progress, device event delivery, or native key/touch release. Those remain product session-service and hardware requirements. Operation ledger behavior is an offline contract only and does not complete roadmap stage 02.
