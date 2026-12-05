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
