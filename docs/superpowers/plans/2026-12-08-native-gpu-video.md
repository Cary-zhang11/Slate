# Windows Native GPU Video Implementation Plan

> **For agentic workers:** Implement and verify each step before enabling the next one. Keep the current pipeline as the default.

**Goal:** Test an opt-in Windows native path that consumes decoder-owned NV12 textures without a CPU pixel round trip.

**Architecture:** Share the presenter D3D11 device with the Media Foundation decoder. Keep decoder output samples on the experimental MTA worker through the GPU blit to the current swap chain. The default CPU path retains its latest-frame slot and separate presenter thread. Stop the experiment per session and resume the existing CPU decoder at a clean reference frame if the GPU path fails.

**Tech Stack:** Rust, Media Foundation, D3D11/DXGI, existing Win32 and Tauri test harnesses.

---

- [x] Add a failing captured-H.264 test for `H264Decoder::new_gpu` and GPU surface output. Retain and run the CPU capture and flush tests from `crates/host-windows/tests/h264_decode_from_capture.rs`.
- [x] Add MF DXGI device-manager negotiation and GPU sample ownership in `crates/host-windows/src/h264_decoder.rs` and `gpu_video.rs`; verify the capture test reports a decoded surface.
- [x] Add GPU presentation to `VideoPresenter` and `D3d11Presenter`; submit the real 1080×2340 replay to a test swap chain without a CPU pixel transfer.
- [x] Wire opt-in and per-session CPU recovery in `apps/desktop/src-tauri/src/video_surface.rs` without changing control or Web mode. Exercise non-keys and the next valid key using Rust tests.
- [ ] Live CPU/GPU/scrcpy A/B and visual parity. Leave hardware experiment opt-in until live parity is measured.

**Offline verification:** The 1080×2340 replay reached both a composition swap chain and a hidden HWND swap chain, including after decoder flush. The two legacy CPU replay checks also passed. Workspace Rust tests, 387 Node tests and the Windows release build passed. This verifies GPU-surface submission, not live latency, observed frame rate, or visual parity.
