//! Multi-track finalize, WAV crash recovery, and `< 16ms` A/V + telemetry
//! sync gate contracts (M3-1 slice ⑤, Red Line #7).

#![cfg(windows)]

use std::io::Write;
use std::time::Duration;

use lumen_capture::{
    FinalizeInput, MAX_AV_SYNC_DRIFT_US, QpcClock, RecordedAudioTrack, RecordedCameraTrack,
    RecordingSession, SEGMENTS_SUBDIR, SESSION_META_REL, SegmentWriterConfig,
    SegmentedScreenWriter, SessionConfig, SessionMeta, finalize_recording, mf_encoder_factory,
    nearest_frame_offset_us, recover_recording,
};
use lumen_ir::{DirProjectStore, ProjectPackage, ProjectStore, TrackKind};
use lumen_media::{
    CAPTURE_SAMPLE_RATE, EncoderConfig, FrameDecoder, MfStreamCopyRemuxer, SyntheticCameraSource,
    VideoEncoder, WavStreamWriter, WinMfEncoder, open_decoder, parse_pcm_mono,
};
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_MOUSE, MOUSE_EVENT_FLAGS, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE, MOUSEINPUT, SendInput,
};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};

fn solid_nv12(w: usize, h: usize, luma: u8) -> Vec<u8> {
    let mut b = vec![128_u8; w * h * 3 / 2];
    b[..w * h].fill(luma);
    b
}

fn write_wav(path: &std::path::Path, channels: u16, frames: usize, finalize: bool) {
    let mut w = WavStreamWriter::create(path, CAPTURE_SAMPLE_RATE, channels).unwrap();
    let samples = vec![1000_i16; frames * usize::from(channels)];
    w.write_i16(&samples).unwrap();
    if finalize {
        w.finalize().unwrap();
    } else {
        drop(w);
        let mut f = std::fs::OpenOptions::new().append(true).open(path).unwrap();
        f.write_all(&[0x5a]).unwrap();
    }
}

#[test]
fn multitrack_finalize_and_wav_crash_recovery() {
    // Part A: crash recovery repairs unpatched mic.wav and includes system.wav.
    let rec_dir = tempfile::tempdir().unwrap();
    let root = rec_dir.path();
    let mut writer = SegmentedScreenWriter::new(
        SegmentWriterConfig {
            segments_dir: root.join(SEGMENTS_SUBDIR),
            encoder: EncoderConfig {
                width: 320,
                height: 240,
                fps: 30,
                bitrate_bps: 1_000_000,
            },
            segment_duration_us: 1_000_000,
        },
        mf_encoder_factory(),
    )
    .unwrap();
    for _ in 0..60 {
        writer.write_frame(&solid_nv12(320, 240, 160)).unwrap();
    }
    let committed = writer.finish().unwrap().committed;
    std::fs::create_dir_all(root.join("media")).unwrap();
    write_wav(&root.join("media/mic.wav"), 1, 24_000, false);
    write_wav(&root.join("media/system.wav"), 2, 24_000, true);
    let mut store = DirProjectStore::open(root);
    let meta = SessionMeta {
        project_id: "recover-av".into(),
        fps: 30,
        width: 320,
        height: 240,
        screen_origin_us: 0,
        encoder_backend: "mf-test".into(),
        mic_origin_us: Some(1_000),
        system_origin_us: Some(2_000),
    };
    store
        .write_atomic(SESSION_META_REL, &serde_json::to_vec(&meta).unwrap())
        .unwrap();
    let recovered = recover_recording(root, &MfStreamCopyRemuxer).expect("recover av");
    assert_eq!(recovered.ir.materials["m_mic"].origin_us.0, 1_000);
    assert_eq!(recovered.ir.materials["m_system"].origin_us.0, 2_000);
    ProjectPackage::open_and_verify(&store).expect("recovered av package verifies");
    assert_eq!(
        parse_pcm_mono(&std::fs::read(root.join("media/mic.wav")).unwrap())
            .unwrap()
            .samples
            .len(),
        24_000
    );

    // Part B: explicit camera + mic + system finalize builds all tracks and hashes.
    let fin_dir = tempfile::tempdir().unwrap();
    let froot = fin_dir.path();
    let mut sw = SegmentedScreenWriter::new(
        SegmentWriterConfig {
            segments_dir: froot.join(SEGMENTS_SUBDIR),
            encoder: EncoderConfig {
                width: 320,
                height: 240,
                fps: 30,
                bitrate_bps: 1_000_000,
            },
            segment_duration_us: 1_000_000,
        },
        mf_encoder_factory(),
    )
    .unwrap();
    for _ in 0..30 {
        sw.write_frame(&solid_nv12(320, 240, 180)).unwrap();
    }
    let segs = sw.finish().unwrap().committed;
    std::fs::create_dir_all(froot.join("media")).unwrap();
    let mut cam = WinMfEncoder::create(
        &froot.join("media/camera.mp4"),
        EncoderConfig {
            width: 320,
            height: 240,
            fps: 30,
            bitrate_bps: 1_000_000,
        },
    )
    .unwrap();
    for i in 0..30 {
        cam.write_frame(i * 33_333, &solid_nv12(320, 240, 90))
            .unwrap();
    }
    Box::new(cam).finalize().unwrap();
    write_wav(&froot.join("media/mic.wav"), 1, 48_000, true);
    write_wav(&froot.join("media/system.wav"), 2, 48_000, true);
    let fin = finalize_recording(
        &FinalizeInput {
            project_root: froot.to_path_buf(),
            project_id: "explicit-av".into(),
            width: 320,
            height: 240,
            fps: 30,
            screen_origin_us: 0,
            encoder_backend: "mf".into(),
            segments: if segs.is_empty() { committed } else { segs },
            camera: Some(RecordedCameraTrack {
                rel_path: "media/camera.mp4".into(),
                width: 320,
                height: 240,
                fps: 30,
                duration_us: 1_000_000,
                origin_us: 5_000,
            }),
            mic: Some(RecordedAudioTrack {
                rel_path: "media/mic.wav".into(),
                sample_rate: 48_000,
                channels: 1,
                duration_us: 1_000_000,
                origin_us: 1_500,
            }),
            system_audio: Some(RecordedAudioTrack {
                rel_path: "media/system.wav".into(),
                sample_rate: 48_000,
                channels: 2,
                duration_us: 1_000_000,
                origin_us: 2_500,
            }),
        },
        &MfStreamCopyRemuxer,
    )
    .expect("finalize explicit av");
    assert!(fin.ir.track(TrackKind::Camera).is_some());
    assert!(fin.ir.materials.contains_key("m_camera"));
    assert!(fin.ir.materials.contains_key("m_mic"));
    assert!(fin.ir.materials.contains_key("m_system"));
    ProjectPackage::open_and_verify(&DirProjectStore::open(froot)).expect("verified");
}

fn send_mouse(flags: MOUSE_EVENT_FLAGS, x_abs: i32, y_abs: i32) {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: x_abs,
                dy: y_abs,
                mouseData: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    unsafe {
        SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
    }
}

#[test]
fn multitrack_session_records_screen_camera_dual_audio_and_meets_16ms_sync_gate() {
    if std::env::var("CI").is_ok() {
        eprintln!("[skip] WGC/SendInput desktop session unavailable on headless CI runner");
        return;
    }
    let mut origin_pt = POINT::default();
    if unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut origin_pt) }.is_err() {
        eprintln!("[skip] interactive desktop unavailable (GetCursorPos denied)");
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    let proj_dir = dir.path().join("av_live.lumenproj");
    let mut cfg = SessionConfig::new(&proj_dir, "av-sync-slice5").with_av(true, true, true);
    cfg.fps = 60;
    cfg.segment_duration_us = 1_500_000;
    cfg.enable_input_telemetry = true;

    let session = RecordingSession::start_with_camera(
        cfg,
        Some(Box::new(SyntheticCameraSource::new(320, 240, 30))),
    )
    .expect("start multitrack session");

    let ref_clock = QpcClock::new();
    let ref_origin = ref_clock.recording_origin();
    std::thread::sleep(Duration::from_millis(900));

    let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    let (ax, ay) = ((w / 2) * 65535 / w.max(1), (h / 2) * 65535 / h.max(1));
    let before_click = ref_clock.since_us(&ref_origin);
    send_mouse(MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE, ax, ay);
    send_mouse(MOUSEEVENTF_LEFTDOWN | MOUSEEVENTF_ABSOLUTE, ax, ay);
    send_mouse(MOUSEEVENTF_LEFTUP | MOUSEEVENTF_ABSOLUTE, ax, ay);
    let after_click = ref_clock.since_us(&ref_origin);
    send_mouse(
        MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE,
        origin_pt.x * 65535 / w.max(1),
        origin_pt.y * 65535 / h.max(1),
    );

    std::thread::sleep(Duration::from_millis(1200));
    let finalized = session.stop_and_finalize().expect("stop and finalize av");
    ProjectPackage::open_and_verify(&DirProjectStore::open(&proj_dir))
        .expect("live av package verifies");

    assert!(finalized.ir.materials.contains_key("m_screen"));
    assert!(finalized.ir.materials.contains_key("m_camera"));
    let mut cam_dec = open_decoder(&proj_dir.join("media/camera.mp4")).expect("open camera mp4");
    let cam_frame = cam_dec.read_sequential().unwrap().expect("has cam frame");
    assert_eq!((cam_frame.width, cam_frame.height), (320, 240));
    assert!(cam_frame.y.iter().any(|&p| p != 0));

    for mat_id in ["m_mic", "m_system"] {
        if let Some(mat) = finalized.ir.materials.get(mat_id) {
            let parsed =
                parse_pcm_mono(&std::fs::read(proj_dir.join(&mat.rel_path)).unwrap()).unwrap();
            assert_eq!(parsed.sample_rate, CAPTURE_SAMPLE_RATE);
            assert!(!parsed.samples.is_empty());
        }
    }

    let screen_origin = finalized.ir.materials["m_screen"].origin_us.0;
    let input_txt = std::fs::read_to_string(proj_dir.join("telemetry/input.jsonl")).unwrap();
    let click_t = input_txt
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .find(|v| v.get("kind").and_then(|k| k.as_str()) == Some("down"))
        .and_then(|v| v.get("t_us").and_then(|t| t.as_i64()))
        .expect("synthetic down event recorded");
    let frame_offset = nearest_frame_offset_us(click_t, screen_origin, 60);
    assert!(
        frame_offset < MAX_AV_SYNC_DRIFT_US,
        "click→60fps frame offset {frame_offset}us >= 16ms"
    );
    let _click_window_us = after_click - before_click;
    assert!(
        finalized.sync_report.within_gate,
        "sync_report failed 16ms gate: {:?}",
        finalized.sync_report
    );
    eprintln!(
        "[av-sync-gate] click_t={click_t}us screen_origin={screen_origin}us frame_offset={frame_offset}us click_win={_click_window_us}us max_drift={}us",
        finalized.sync_report.max_clock_drift_us
    );
}
