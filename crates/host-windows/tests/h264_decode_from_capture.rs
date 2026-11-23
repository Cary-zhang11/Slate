#![cfg(target_os = "windows")]

use device_console_host_windows::h264_decoder::{DecodedFrame, H264Decoder};
use std::fs;
use std::path::PathBuf;

fn captured(name: &str) -> Option<Vec<u8>> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../evidence/local/h264-dump")
        .join(name);
    fs::read(&path).ok()
}

/// Feed packets exactly as the live loop does: config once at construction,
/// then key frame and deltas as separate packets.
fn decode_like_live_loop() -> Option<DecodedFrame> {
    let config = captured("config.bin")?;
    let key = captured("key.bin")?;
    let mut decoder = H264Decoder::new(1080, 2340, &config).expect("decoder init");
    let mut frame = decoder.decode(&key).expect("decode key frame");
    for index in 1..=10 {
        if frame.is_some() {
            break;
        }
        let Some(delta) = captured(&format!("delta-{index:02}.bin")) else {
            break;
        };
        frame = decoder.decode(&delta).expect("decode delta");
    }
    Some(frame.expect("captured scrcpy stream produced no decoded output"))
}

#[test]
fn decodes_captured_scrcpy_stream_to_visible_pixels() {
    let Some(frame) = decode_like_live_loop() else {
        eprintln!("skipping: evidence/local/h264-dump not present");
        return;
    };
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
