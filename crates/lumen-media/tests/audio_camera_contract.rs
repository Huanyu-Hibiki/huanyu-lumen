//! Real-machine WASAPI dual-track audio + MF camera contract tests (M3-1 slice ⑤).

#![cfg(windows)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use lumen_media::{
    AudioCaptureError, AudioTrackKind, CAPTURE_SAMPLE_RATE, CameraSource, MfCameraSource,
    SyntheticCameraSource, WasapiAudioCapture, list_cameras, parse_pcm_mono,
};

#[test]
fn wasapi_mic_and_loopback_capture_48khz_wav_within_sync_budget() {
    let dir = tempfile::tempdir().unwrap();
    let t0 = Instant::now();
    let clock: Arc<dyn Fn() -> i64 + Send + Sync> =
        Arc::new(move || t0.elapsed().as_micros() as i64);

    let mic = WasapiAudioCapture::start(
        AudioTrackKind::Mic,
        dir.path().join("mic.wav"),
        Arc::clone(&clock),
        Duration::from_millis(250),
    );
    let sys = WasapiAudioCapture::start(
        AudioTrackKind::SystemLoopback,
        dir.path().join("system.wav"),
        Arc::clone(&clock),
        Duration::from_millis(250),
    );

    let mic = match mic {
        Ok(m) => Some(m),
        Err(AudioCaptureError::NoDevice(_)) => None,
        Err(e) => panic!("mic capture start failed: {e}"),
    };
    let sys = match sys {
        Ok(s) => Some(s),
        Err(AudioCaptureError::NoDevice(_)) => None,
        Err(e) => panic!("system loopback start failed: {e}"),
    };
    if mic.is_none() && sys.is_none() {
        eprintln!("[skip] no audio devices available");
        return;
    }

    std::thread::sleep(Duration::from_millis(1500));

    for (label, cap, expected_ch) in [("mic", mic, 1_u16), ("system", sys, 2_u16)] {
        let Some(cap) = cap else { continue };
        let report = cap.stop().expect("stop audio capture");
        assert_eq!(report.sample_rate, CAPTURE_SAMPLE_RATE, "{label} rate");
        assert_eq!(report.channels, expected_ch, "{label} channels");
        assert!(
            (1_000_000..=2_200_000).contains(&report.duration_us),
            "{label} duration_us = {}",
            report.duration_us
        );
        let drift = (report.duration_us - report.wall_span_us).abs();
        eprintln!(
            "[audio-sync] {label}: origin={}us dur={}us wall={}us drift={}us",
            report.origin_us, report.duration_us, report.wall_span_us, drift
        );
        assert!(
            drift < 16_000,
            "{label} drift {drift}us exceeded 16ms gate (dur={}, wall={})",
            report.duration_us,
            report.wall_span_us
        );
        let wav = std::fs::read(&report.path).expect("wav file written");
        let parsed = parse_pcm_mono(&wav).expect("wav parses");
        assert_eq!(parsed.sample_rate, CAPTURE_SAMPLE_RATE);
        assert!(!parsed.samples.is_empty());
    }
}

#[test]
fn mf_list_cameras_enumerates_without_error() {
    let cams = list_cameras().expect("MFEnumDeviceSources succeeds");
    eprintln!("[camera] enumerated {} camera(s)", cams.len());
    if let Some(first) = cams.first() {
        let mut cam = MfCameraSource::open(first.index).expect("open camera 0");
        let frame = cam.read_frame().expect("read frame");
        assert!(frame.is_some(), "expected at least one frame from camera 0");
    }
}

#[test]
fn synthetic_camera_source_produces_valid_nv12_frames() {
    let mut cam = SyntheticCameraSource::new(320, 240, 30).with_max_frames(5);
    let mut count = 0;
    while let Some(frame) = cam.read_frame().expect("read synthetic") {
        assert_eq!((frame.width, frame.height), (320, 240));
        assert_eq!(frame.nv12.len(), 320 * 240 * 3 / 2);
        assert!(frame.nv12[..320 * 240].iter().any(|&p| p != 0));
        count += 1;
    }
    assert_eq!(count, 5);
}
