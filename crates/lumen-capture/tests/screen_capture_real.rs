//! Real-machine WGC capture contract (M3-1 slice 3): recording the primary
//! monitor for 2 s must produce a decodable MP4 at the recorded resolution
//! with the requested cadence, cursor-free encoding being verified later at
//! the frame level (slice ④ visual gates).

#![cfg(windows)]

use std::path::PathBuf;

use lumen_capture::{QpcClock, RecorderConfig, ensure_parent, primary_monitor_map, record_screen};
use lumen_media::{FrameDecoder, open_decoder};
use windows::Win32::Foundation::POINT;

#[test]
fn records_two_seconds_of_decodable_screen_video() {
    if std::env::var("CI").is_ok() {
        eprintln!("[skip] WGC display capture unavailable on headless CI runner");
        return;
    }
    let mut cursor_pos = POINT::default();
    if unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut cursor_pos) }.is_err() {
        eprintln!("[skip] interactive desktop unavailable (GetCursorPos denied)");
        return;
    }

    let map = match primary_monitor_map() {
        Ok(map) => map,
        Err(e) => panic!("primary monitor: {e}"),
    };

    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("media/screen-000.mp4");
    ensure_parent(&out).expect("media dir");

    let clock = QpcClock::new();
    let origin = clock.recording_origin();
    let config = RecorderConfig {
        out: out.clone(),
        fps: 30,
        bitrate_bps: 8_000_000,
        duration_us: 2_000_000,
    };
    let stats = record_screen(clock, origin, &config).expect("record_screen succeeds");
    assert!(
        stats.frames_captured >= 1,
        "at least one WGC frame captured"
    );

    // Cadence: 2 s at 30 fps ≈ 60 frames (a few dropped frames are allowed;
    // the MP4 timeline stays cadence-complete regardless).
    assert!(
        (50..=72).contains(&stats.frames_encoded),
        "frames_encoded = {}",
        stats.frames_encoded
    );
    assert_eq!(stats.width, map.width as u32, "captured at monitor width");
    assert_eq!(
        stats.height, map.height as u32,
        "captured at monitor height"
    );

    let bytes = std::fs::read(&stats.path).expect("mp4 written");
    assert!(
        bytes.len() > 200_000,
        "a 2 s screen recording is not a stub"
    );
    assert_eq!(&bytes[4..8], b"ftyp", "MP4 file type box");

    // Duration from the mvhd box must be ≈ 2 s.
    let duration = lumen_media::mp4_duration_seconds(&bytes).expect("mvhd duration");
    assert!(
        (1.5..=2.5).contains(&duration),
        "mvhd duration {duration}s, expected ≈2s"
    );

    // The export-side decoder must open it and see the recorded dimensions.
    let mut decoder = open_decoder(&PathBuf::from(&stats.path)).expect("decoder opens");
    let first = decoder
        .read_sequential()
        .expect("read first frame")
        .expect("has frames");
    assert_eq!(first.width, map.width as u32);
    assert_eq!(first.height, map.height as u32);
    assert!(
        first.y.iter().any(|&p| p != 0),
        "decoded frame luma is non-blank"
    );
}
