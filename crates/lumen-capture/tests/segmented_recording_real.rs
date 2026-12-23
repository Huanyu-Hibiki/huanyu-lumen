//! Real-machine segmented recording and crash recovery contracts (M3-1 slice ④).

#![cfg(windows)]

use std::time::Duration;

use lumen_capture::{
    RecordingSession, SEGMENTS_SUBDIR, SessionConfig, list_committed_segments, primary_monitor_map,
    recover_recording,
};
use lumen_ir::{DirProjectStore, ProjectPackage};
use lumen_media::{
    FrameDecoder, MfStreamCopyRemuxer, mp4_duration_seconds, mp4_top_level_boxes, open_decoder,
};
use windows::Win32::Foundation::POINT;

fn desktop_interactive() -> bool {
    if std::env::var("CI").is_ok() {
        return false;
    }
    let mut pt = POINT::default();
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt) }.is_ok()
}

fn assert_standard_mp4(bytes: &[u8]) {
    let boxes = mp4_top_level_boxes(bytes);
    assert_eq!(boxes.first().map(|(k, _, _)| k), Some(b"ftyp"));
    assert!(boxes.iter().any(|(k, _, _)| k == b"moov"));
    assert!(boxes.iter().any(|(k, _, _)| k == b"mdat"));
    assert!(!boxes.iter().any(|(k, _, _)| k == b"moof"));
}

#[test]
fn live_segmented_session_finalizes_to_verified_lumenproj() {
    if !desktop_interactive() {
        eprintln!("[skip] interactive desktop unavailable (GetCursorPos denied)");
        return;
    }
    let map = primary_monitor_map().expect("primary monitor");
    let dir = tempfile::tempdir().unwrap();
    let proj_dir = dir.path().join("live.lumenproj");

    let mut cfg = SessionConfig::new(&proj_dir, "live-slice4");
    cfg.fps = 30;
    cfg.segment_duration_us = 1_000_000;
    cfg.enable_input_telemetry = true;

    let session = RecordingSession::start(cfg).expect("start recording session");
    std::thread::sleep(Duration::from_millis(2600));
    let finalized = session.stop_and_finalize().expect("stop and finalize");

    assert!(
        finalized.remux.segments_merged >= 2,
        "expected >= 2 segments, got {}",
        finalized.remux.segments_merged
    );
    assert!(!proj_dir.join(".recording").exists());
    ProjectPackage::open_and_verify(&DirProjectStore::open(&proj_dir))
        .expect("live package verifies");

    let mp4_path = proj_dir.join("media/screen-000.mp4");
    let bytes = std::fs::read(&mp4_path).expect("screen mp4 exists");
    assert_standard_mp4(&bytes);
    let dur = mp4_duration_seconds(&bytes).expect("mvhd duration");
    assert!((1.8..=3.5).contains(&dur), "duration = {dur}s");

    let mut dec = open_decoder(&mp4_path).expect("decoder opens");
    let frame0 = dec
        .read_sequential()
        .expect("read frame 0")
        .expect("has frame 0");
    assert_eq!(
        (frame0.width, frame0.height),
        (map.width as u32, map.height as u32)
    );
    assert!(frame0.y.iter().any(|&p| p != 0), "frame 0 is non-blank");

    let later = dec.seek_and_read(1_200_000).expect("seek past segment 0");
    assert_eq!(
        (later.width, later.height),
        (map.width as u32, map.height as u32)
    );
    assert!(later.y.iter().any(|&p| p != 0), "seeked frame is non-blank");
}

#[test]
fn forced_abort_leaves_committed_segments_recoverable() {
    if !desktop_interactive() {
        eprintln!("[skip] interactive desktop unavailable (GetCursorPos denied)");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let proj_dir = dir.path().join("aborted.lumenproj");

    let mut cfg = SessionConfig::new(&proj_dir, "abort-slice4");
    cfg.fps = 30;
    cfg.segment_duration_us = 1_000_000;
    cfg.enable_input_telemetry = false;

    let session = RecordingSession::start(cfg).expect("start recording session");
    std::thread::sleep(Duration::from_millis(2400));
    session.abort_without_finalize();

    let committed = list_committed_segments(&proj_dir.join(SEGMENTS_SUBDIR)).unwrap();
    assert!(
        !committed.is_empty(),
        "expected >= 1 committed segment after 2.4s recording"
    );

    let recovered = recover_recording(&proj_dir, &MfStreamCopyRemuxer).expect("recover succeeds");
    assert!(recovered.remux.segments_merged >= 1);
    ProjectPackage::open_and_verify(&DirProjectStore::open(&proj_dir))
        .expect("recovered package verifies");

    let mp4_path = proj_dir.join("media/screen-000.mp4");
    let mut dec = open_decoder(&mp4_path).expect("decoder opens recovered");
    let frame = dec
        .read_sequential()
        .expect("read frame 0")
        .expect("has frame");
    assert!(
        frame.y.iter().any(|&p| p != 0),
        "recovered frame is non-blank"
    );
}
