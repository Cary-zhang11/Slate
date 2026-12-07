# Mirror Video Setting Hints Implementation Plan

> Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Explain each video setting beside its input, and prevent saving numbers outside Slate's existing limits without changing the current stream.

**Architecture:** Use the existing info icon as a hover/focus trigger rather than adding always-visible copy or a modal. Show the purpose, suggested range, and accepted range; keep accepted limits compatible with existing configuration and show an inline error instead of clamping.

**Tech Stack:** React, TypeScript, CSS, headless Chromium, Tauri.

---

- [x] Extend `tests/validation/mirror-video-settings.test.mjs` to cover tooltip text and interaction, blocking invalid submissions, accepting boundaries, and retaining the existing save and reload behavior. Run it first and confirm the missing UI fails.
- [x] In `apps/desktop/src/features/inspector/MirrorVideoSettings.tsx`, define help and validation per field. Recommended: 1280–1600 px, 60–90 FPS, 12–20 Mbps. Accepted: 0 or an integer 256–4096 px, 0–240 FPS, 1–100 Mbps; zero means unlimited where accepted. Disable Save while invalid and guard the submit handler as well. Style the hints and field errors in `apps/desktop/src/styles.css`, using sidebar theme colors.
- [x] Run `npm test` and review the diff without modifying the connected device or current mirroring session.
