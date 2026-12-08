#![cfg(target_os = "windows")]

use device_console_host_windows::h264_decoder::{DecodedFrame, H264Decoder};
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

/// Feed packets exactly as the live loop does: config once at construction,
/// then key frame and deltas as separate packets.
fn decode_like_live_loop(capture_dir: &Path) -> DecodedFrame {
    let required = |name| {
        let path = capture_dir.join(name);
        fs::read(&path)
            .unwrap_or_else(|err| panic!("cannot read capture {}: {err}", path.display()))
    };
    let config = required("config.bin");
    let key = required("key.bin");
    let mut decoder = H264Decoder::new(1080, 2340, &config).expect("decoder init");
    let mut frame = decoder.decode(&key).expect("decode key frame");
    for index in 1..=10 {
        if frame.is_some() {
            break;
        }
        let path = capture_dir.join(format!("delta-{index:02}.bin"));
        let delta = match fs::read(&path) {
            Ok(delta) => delta,
            Err(err) if err.kind() == ErrorKind::NotFound => break,
            Err(err) => panic!("cannot read capture {}: {err}", path.display()),
        };
        frame = decoder.decode(&delta).expect("decode delta");
    }
    frame.expect("captured scrcpy stream produced no decoded output")
}

/// Run with `cargo test -p device-console-host-windows --test h264_decode_from_capture -- --ignored`.
#[test]
#[ignore = "requires local scrcpy packets in evidence/local/h264-dump; run manually"]
fn decodes_captured_scrcpy_stream_to_visible_pixels() {
    let capture_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../evidence/local/h264-dump");
    let frame = decode_like_live_loop(&capture_dir);
    assert_eq!((frame.width, frame.height), (1080, 2340));
    assert!(frame.plane_height >= frame.height);

    let bgra = frame.to_bgra();
    assert_eq!(bgra.len(), 1080 * 2340 * 4);
    let non_black = bgra
        .chunks_exact(4)
        .filter(|px| px[0] > 16 || px[1] > 16 || px[2] > 16)
        .count();
    let ratio = non_black as f64 / (1080.0 * 2340.0);
    eprintln!("non-black pixel ratio = {ratio:.3}");
    assert!(ratio > 0.2, "decoded frame is mostly black: {ratio:.3}");
}

#[test]
#[ignore = "requires local scrcpy packets in evidence/local/h264-dump; run manually"]
fn resync_flushes_native_decoder_and_can_decode_the_next_keyframe() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../evidence/local/h264-dump");
    let config = fs::read(dir.join("config.bin")).expect("config packet");
    let key = fs::read(dir.join("key.bin")).expect("key packet");
    let mut decoder = H264Decoder::new(1080, 2340, &config).expect("decoder init");
    for restart in [false, true] {
        if restart {
            decoder
                .restart_from_header(&config)
                .expect("flush and queue SPS/PPS");
        }
        let mut frame = decoder.decode(&key).expect("decode keyframe");
        for index in 1..=10 {
            if frame.is_some() {
                break;
            }
            let Ok(bytes) = fs::read(dir.join(format!("delta-{index:02}.bin"))) else {
                break;
            };
            frame = decoder.decode(&bytes).expect("decode delta");
        }
        let frame = frame.expect("decoder did not produce output from a complete chain");
        assert_eq!((frame.width, frame.height), (1080, 2340));
    }
}

#[test]
#[ignore = "hardware probe; requires local scrcpy packets and a D3D11 video-capable adapter"]
fn captured_h264_uses_a_gpu_nv12_surface() {
    use device_console_host_windows::d3d11_presenter::D3d11Presenter;
    use device_console_host_windows::gpu_video::VideoCom;

    let _com = VideoCom::enter().unwrap();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../evidence/local/h264-dump");
    let config = fs::read(dir.join("config.bin")).expect("config packet");
    let key = fs::read(dir.join("key.bin")).expect("key packet");
    let composition = D3d11Presenter::new_composition(1080, 2340).expect("composition swap chain");
    replay_gpu_capture(composition, &config, &key, &dir);

    // The default native mode is an HWND swap chain. Use a hidden window and
    // a smaller output so the probe exercises the video processor's scaling.
    use windows::core::w;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_OVERLAPPEDWINDOW,
    };
    struct HiddenWindow {
        handle: HWND,
    }
    impl Drop for HiddenWindow {
        fn drop(&mut self) {
            let _ = unsafe { DestroyWindow(self.handle) };
        }
    }
    let window = HiddenWindow {
        handle: unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!("Slate GPU test"),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                360,
                780,
                None,
                None,
                None,
                None,
            )
            .expect("hidden HWND")
        },
    };
    let popup = D3d11Presenter::new(window.handle.0 as isize, 360, 780).expect("popup swap chain");
    replay_gpu_capture(popup, &config, &key, &dir);
}

fn replay_gpu_capture(
    mut presenter: device_console_host_windows::d3d11_presenter::D3d11Presenter,
    config: &[u8],
    key: &[u8],
    dir: &Path,
) {
    use device_console_host_windows::presenter::VideoPresenter;

    let device = presenter.gpu_decode_device().expect("video-capable device");
    let mut decoder = H264Decoder::new_gpu(1080, 2340, config, &device).expect("DXGI decoder");
    for reset in [false, true] {
        if reset {
            decoder
                .restart_from_header(config)
                .expect("flush GPU decoder");
        }
        let mut frame = decoder.decode_surface(key).expect("decode key to GPU");
        for index in 1..=10 {
            if frame.is_some() {
                break;
            }
            let bytes = fs::read(dir.join(format!("delta-{index:02}.bin"))).expect("delta packet");
            frame = decoder.decode_surface(&bytes).expect("decode delta to GPU");
        }
        let frame = frame.expect("decoder did not produce an NV12 surface");
        assert_eq!(frame.size(), (1080, 2340));
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(500);
        while !presenter
            .present_gpu_nv12(&frame)
            .expect("present NV12 surface on GPU")
        {
            assert!(
                std::time::Instant::now() < deadline,
                "test swap chain stayed busy"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}
