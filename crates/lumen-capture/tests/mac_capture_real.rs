//! Real-machine macOS capture loop contracts (M3-2 slice ④):
//! `ScreenCaptureKit` NV12 + system audio, `MacMouseTracker` 60 Hz polling,
//! `SyntheticCameraSource` multi-track finalize, crash recovery, and `< 16ms` sync gate.

#![cfg(target_os = "macos")]

use std::sync::mpsc;
use std::time::Duration;

use lumen_capture::{
    CaptureExclusionGuard, MouseTracker, QpcClock, RecordingSession, SEGMENTS_SUBDIR,
    SessionConfig, TelemetryEvent, is_window_capture_excluded, list_committed_segments,
    primary_monitor_map, recover_recording, screen_capture_preflight,
};
use lumen_ir::{DirProjectStore, ProjectPackage};
use lumen_media::{
    FrameDecoder, SyntheticCameraSource, mp4_duration_seconds, mp4_top_level_boxes, open_decoder,
    open_default_remuxer,
};

fn assert_standard_mp4(bytes: &[u8]) {
    let boxes = mp4_top_level_boxes(bytes);
    assert_eq!(boxes.first().map(|(k, _, _)| k), Some(b"ftyp"));
    assert!(boxes.iter().any(|(k, _, _)| k == b"moov"));
    assert!(boxes.iter().any(|(k, _, _)| k == b"mdat"));
    assert!(!boxes.iter().any(|(k, _, _)| k == b"moof"));
}

/// Serializes the real `ScreenCaptureKit` sessions: the product runs exactly one
/// recording at a time, and two concurrent SCK streams + VideoToolbox encoders
/// only add drift noise to the 16 ms sync gate under load.
static SCK_SESSION_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn lock_sck_session() -> std::sync::MutexGuard<'static, ()> {
    SCK_SESSION_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A sleeping or detached display makes `SCShareableContent` return zero displays. That is an
/// environment condition (CODING_STANDARDS §2.5: skip when the hardware is unavailable), not a
/// product regression — skip instead of failing the gate on a machine left idle for 10 minutes.
fn start_or_skip_without_display<T>(
    res: Result<T, lumen_capture::CaptureError>,
    what: &str,
) -> Option<T> {
    match res {
        Ok(v) => Some(v),
        Err(e) if e.to_string().contains("no shareable display") => {
            eprintln!("[skip] {what}: no shareable display (display asleep or detached?)");
            None
        }
        Err(e) => panic!("{what}: {e}"),
    }
}

#[test]
fn mac_mouse_tracker_starts_samples_and_stops_cleanly() {
    // Environment-dependent (CODING_STANDARDS §2.5): skip, never fail, without a display.
    let Ok(map) = primary_monitor_map() else {
        eprintln!("[skip] mac_mouse_tracker: no display metrics available");
        return;
    };
    assert!(map.width > 0 && map.height > 0);
    assert_eq!(map.width % 2, 0);
    assert_eq!(map.height % 2, 0);

    let clock = QpcClock::new();
    let origin = clock.recording_origin();
    let (tx, rx) = mpsc::channel::<TelemetryEvent>();
    let tracker = MouseTracker::start(clock, origin, map, tx).expect("mouse tracker starts");
    std::thread::sleep(Duration::from_millis(250));
    tracker.stop();

    let events: Vec<TelemetryEvent> = rx.try_iter().collect();
    assert!(
        !events.is_empty(),
        "expected at least the initial mouse position sample"
    );
}

#[test]
fn mac_window_exclusion_rejects_null_handle() {
    assert!(CaptureExclusionGuard::exclude(0).is_err());
    assert!(is_window_capture_excluded(0).is_err());
}

#[test]
fn mac_sck_live_segmented_recording_finalizes_with_camera_and_meets_sync_gate() {
    if std::env::var("CI").is_ok() || !screen_capture_preflight() {
        eprintln!("[skip] Screen Recording permission unavailable or running on CI");
        return;
    }
    let _sck = lock_sck_session();
    let dir = tempfile::tempdir().unwrap();
    let proj_dir = dir.path().join("mac_live.lumenproj");

    let mut cfg = SessionConfig::new(&proj_dir, "mac-live-slice4").with_av(false, true, true);
    cfg.fps = 30;
    cfg.segment_duration_us = 1_000_000;
    cfg.enable_input_telemetry = true;

    let Some(session) = start_or_skip_without_display(
        RecordingSession::start_with_camera(
            cfg,
            Some(Box::new(SyntheticCameraSource::new(320, 240, 30))),
        ),
        "start macOS SCK recording session",
    ) else {
        return;
    };
    std::thread::sleep(Duration::from_millis(2500));
    let finalized = session.stop_and_finalize().expect("stop and finalize");

    assert!(
        finalized.remux.segments_merged >= 2,
        "expected >= 2 segments, got {}",
        finalized.remux.segments_merged
    );
    assert!(!proj_dir.join(".recording").exists());
    ProjectPackage::open_and_verify(&DirProjectStore::open(&proj_dir))
        .expect("macOS live package verifies");

    let mp4_path = proj_dir.join("media/screen-000.mp4");
    let bytes = std::fs::read(&mp4_path).expect("screen mp4 exists");
    assert_standard_mp4(&bytes);
    let dur = mp4_duration_seconds(&bytes).expect("mvhd duration");
    assert!((1.8..=4.0).contains(&dur), "duration = {dur}s");

    let mut dec = open_decoder(&mp4_path).expect("VideoToolbox decoder opens");
    let frame0 = dec
        .read_sequential()
        .expect("read frame 0")
        .expect("has frame 0");
    assert!(frame0.y.iter().any(|&p| p != 0), "frame 0 is non-blank");
    let later = dec.seek_and_read(1_200_000).expect("seek past segment 0");
    assert!(later.y.iter().any(|&p| p != 0), "seeked frame is non-blank");

    let cam_path = proj_dir.join("media/camera.mp4");
    let mut cam_dec = open_decoder(&cam_path).expect("camera mp4 opens");
    let cam_frame = cam_dec.read_sequential().unwrap().expect("camera frame 0");
    assert_eq!((cam_frame.width, cam_frame.height), (320, 240));
    assert!(cam_frame.y.iter().any(|&p| p != 0));

    let input_txt = std::fs::read_to_string(proj_dir.join("telemetry/input.jsonl")).unwrap();
    for line in input_txt.lines() {
        assert!(serde_json::from_str::<serde_json::Value>(line).is_ok());
    }
    let sem_txt = std::fs::read_to_string(proj_dir.join("telemetry/semantic.jsonl")).unwrap();
    for line in sem_txt.lines() {
        assert!(serde_json::from_str::<serde_json::Value>(line).is_ok());
    }
    assert!(
        finalized.sync_report.within_gate,
        "sync_report failed 16ms gate: {:?}",
        finalized.sync_report
    );
    eprintln!(
        "[mac-sck-gate] merged={} dur={dur:.3}s res={}x{} max_drift={}us system_audio={}",
        finalized.remux.segments_merged,
        frame0.width,
        frame0.height,
        finalized.sync_report.max_clock_drift_us,
        finalized.ir.materials.contains_key("m_system")
    );
}

#[test]
fn mac_sck_forced_abort_leaves_committed_segments_recoverable() {
    if std::env::var("CI").is_ok() || !screen_capture_preflight() {
        eprintln!("[skip] Screen Recording permission unavailable or running on CI");
        return;
    }
    let _sck = lock_sck_session();
    let dir = tempfile::tempdir().unwrap();
    let proj_dir = dir.path().join("mac_aborted.lumenproj");

    let mut cfg = SessionConfig::new(&proj_dir, "mac-abort-slice4");
    cfg.fps = 30;
    cfg.segment_duration_us = 1_000_000;
    cfg.enable_input_telemetry = false;

    let Some(session) =
        start_or_skip_without_display(RecordingSession::start(cfg), "start macOS SCK session")
    else {
        return;
    };
    std::thread::sleep(Duration::from_millis(2400));
    session.abort_without_finalize();

    let committed = list_committed_segments(&proj_dir.join(SEGMENTS_SUBDIR)).unwrap();
    assert!(
        !committed.is_empty(),
        "expected >= 1 committed segment after 2.4s recording"
    );
    let remuxer = open_default_remuxer().unwrap();
    let recovered = recover_recording(&proj_dir, remuxer.as_ref()).expect("recover succeeds");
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
