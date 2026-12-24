//! Contract tests for segmented finalize, manifest verification, timestamp
//! clamping, and crash recovery (no interactive desktop required).

#![cfg(any(windows, target_os = "macos"))]

use lumen_capture::{
    FinalizeInput, SEGMENTS_SUBDIR, SESSION_META_REL, SegmentWriterConfig, SegmentedScreenWriter,
    SessionMeta, finalize_recording, native_encoder_factory, recover_recording,
};
use lumen_ir::{
    DirProjectStore, PackageError, ProjectPackage, ProjectStore, SegmentAnchor, TrackKind,
};
use lumen_media::{
    EncoderConfig, FrameDecoder, mp4_duration_seconds, open_decoder, open_default_remuxer,
};

fn solid_nv12(width: usize, height: usize, luma: u8) -> Vec<u8> {
    let y_len = width * height;
    let mut buf = vec![128_u8; y_len * 3 / 2];
    buf[..y_len].fill(luma);
    buf
}

fn seg_cfg(root: &std::path::Path) -> SegmentWriterConfig {
    SegmentWriterConfig {
        segments_dir: root.join(SEGMENTS_SUBDIR),
        encoder: EncoderConfig {
            width: 320,
            height: 240,
            fps: 30,
            bitrate_bps: 1_000_000,
        },
        segment_duration_us: 1_000_000,
    }
}

#[test]
fn finalize_builds_verified_package_and_clamps_late_clicks() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut writer = SegmentedScreenWriter::new(seg_cfg(root), native_encoder_factory()).unwrap();
    for i in 0..75 {
        let luma = if i < 30 { 200 } else { 90 };
        writer.write_frame(&solid_nv12(320, 240, luma)).unwrap();
    }
    let summary = writer.finish().unwrap();
    assert_eq!(summary.committed.len(), 3);

    std::fs::create_dir_all(root.join("telemetry")).unwrap();
    std::fs::write(
        root.join("telemetry/input.jsonl"),
        concat!(
            r#"{"button":"left","kind":"down","t_us":500000,"u":0.5,"v":0.35}"#,
            "\n",
            r#"{"button":"left","kind":"down","t_us":2400000,"u":0.6,"v":0.6}"#,
            "\n"
        ),
    )
    .unwrap();
    std::fs::write(
        root.join("telemetry/semantic.jsonl"),
        concat!(
            r#"{"click_id":"clk_0","container":null,"element":{"name":"Deploy","rect":[0.4,0.3,0.2,0.1]},"t_us":500000,"tier":"named","trigger":"click","u":0.5,"v":0.35,"vocabulary":["Deploy"],"window":{"name":"IDE","rect":[0.0,0.0,1.0,1.0]}}"#,
            "\n",
            r#"{"click_id":"clk_1","container":null,"element":{"name":"Save","rect":[0.5,0.5,0.2,0.1]},"t_us":2400000,"tier":"named","trigger":"click","u":0.6,"v":0.6,"vocabulary":["Save"],"window":{"name":"IDE","rect":[0.0,0.0,1.0,1.0]}}"#,
            "\n"
        ),
    )
    .unwrap();

    let finalized = finalize_recording(
        &FinalizeInput {
            project_root: root.to_path_buf(),
            project_id: "slice4-contract".into(),
            width: 320,
            height: 240,
            fps: 30,
            screen_origin_us: 12_345,
            encoder_backend: summary.backend_label.unwrap_or_else(|| "mf".into()),
            segments: summary.committed,
            camera: None,
            mic: None,
            system_audio: None,
        },
        open_default_remuxer().unwrap().as_ref(),
    )
    .expect("finalize succeeds");

    assert_eq!(finalized.remux.segments_merged, 3);
    assert!(!root.join(".recording").exists());

    let store = DirProjectStore::open(root);
    let verified = ProjectPackage::open_and_verify(&store).expect("package verifies");
    assert_eq!(
        verified.project.ir.materials["m_screen"].origin_us.0,
        12_345
    );
    assert!(verified.manifest.files.contains_key("media/screen-000.mp4"));
    assert!(
        verified
            .manifest
            .files
            .contains_key("telemetry/input.jsonl")
    );
    assert!(
        verified
            .manifest
            .files
            .contains_key("telemetry/semantic.jsonl")
    );

    let duration_us = verified.project.ir.materials["m_screen"].duration_us.0;
    for kind in [TrackKind::Zoom, TrackKind::Step] {
        let track = verified.project.ir.track(kind).expect("track present");
        assert!(!track.segments.is_empty(), "{kind:?} should have segments");
        for seg in &track.segments {
            if let SegmentAnchor::Derived { anchor } = &seg.anchor {
                assert!(anchor.source[1].0 <= duration_us, "clamped to duration");
            }
        }
    }

    // Tampering with media bytes must trigger HashMismatch.
    let mp4_path = root.join("media/screen-000.mp4");
    let mut bytes = std::fs::read(&mp4_path).unwrap();
    let idx = bytes.len() / 2;
    bytes[idx] ^= 0xff;
    std::fs::write(&mp4_path, &bytes).unwrap();
    let err = ProjectPackage::open_and_verify(&store).expect_err("tamper rejected");
    assert!(matches!(err, PackageError::HashMismatch { .. }), "{err:?}");
}

#[test]
fn recover_after_abort_and_truncated_jsonl_produces_verified_package() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut writer = SegmentedScreenWriter::new(seg_cfg(root), native_encoder_factory()).unwrap();
    for i in 0..75 {
        let luma = if i < 30 { 180 } else { 70 };
        writer.write_frame(&solid_nv12(320, 240, luma)).unwrap();
    }
    let committed = writer.abort_unfinalized();
    assert_eq!(committed.len(), 2);

    let mut store = DirProjectStore::open(root);
    let meta = SessionMeta {
        project_id: "recovered-test".into(),
        fps: 30,
        width: 320,
        height: 240,
        screen_origin_us: 0,
        encoder_backend: "mf-test".into(),
        mic_origin_us: None,
        system_origin_us: None,
    };
    store
        .write_atomic(SESSION_META_REL, &serde_json::to_vec(&meta).unwrap())
        .unwrap();
    std::fs::create_dir_all(root.join("telemetry")).unwrap();
    std::fs::write(
        root.join("telemetry/input.jsonl"),
        "{\"kind\":\"move\",\"t_us\":10000,\"u\":0.2,\"v\":0.3}\n{\"kind\":\"move\",\"t_us\":",
    )
    .unwrap();

    let remuxer = open_default_remuxer().unwrap();
    let recovered = recover_recording(root, remuxer.as_ref()).expect("recover succeeds");
    assert_eq!(recovered.remux.segments_merged, 2);
    ProjectPackage::open_and_verify(&store).expect("recovered package verifies");

    let sanitized = std::fs::read_to_string(root.join("telemetry/input.jsonl")).unwrap();
    let lines: Vec<&str> = sanitized.lines().collect();
    assert_eq!(lines.len(), 1);
    assert!(serde_json::from_str::<serde_json::Value>(lines[0]).is_ok());

    let mp4_path = root.join("media/screen-000.mp4");
    let bytes = std::fs::read(&mp4_path).unwrap();
    let dur = mp4_duration_seconds(&bytes).expect("mvhd duration");
    assert!((1.8..=2.2).contains(&dur), "recovered duration = {dur}s");
    let mut dec = open_decoder(&mp4_path).expect("decoder opens recovered mp4");
    assert!(dec.read_sequential().unwrap().is_some());
}

// ---- 2026-12-24 review: segment integrity + camera origin recovery ----------------

fn three_committed_segments(root: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut writer = SegmentedScreenWriter::new(seg_cfg(root), native_encoder_factory()).unwrap();
    for i in 0..75 {
        writer
            .write_frame(&solid_nv12(320, 240, if i < 30 { 200 } else { 90 }))
            .unwrap();
    }
    writer.finish().unwrap().committed
}

fn corrupt(path: &std::path::Path) {
    std::fs::write(path, b"not an mp4").unwrap();
}

fn write_session_meta(root: &std::path::Path) {
    let mut store = DirProjectStore::open(root);
    let meta = SessionMeta {
        project_id: "integrity-test".into(),
        fps: 30,
        width: 320,
        height: 240,
        screen_origin_us: 0,
        encoder_backend: "mf-test".into(),
        mic_origin_us: None,
        system_origin_us: None,
    };
    store
        .write_atomic(SESSION_META_REL, &serde_json::to_vec(&meta).unwrap())
        .unwrap();
    std::fs::create_dir_all(root.join("telemetry")).unwrap();
    std::fs::write(
        root.join("telemetry/input.jsonl"),
        "{\"kind\":\"move\",\"t_us\":10000,\"u\":0.2,\"v\":0.3}\n",
    )
    .unwrap();
}

/// Concatenating over an unreadable middle segment shifts every later frame
/// under the click telemetry: the package must fail to finalize instead.
#[test]
fn finalize_rejects_an_unreadable_committed_segment_instead_of_shifting_the_timeline() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let committed = three_committed_segments(root);
    write_session_meta(root);
    corrupt(&committed[1]);
    let err = finalize_recording(
        &FinalizeInput {
            project_root: root.to_path_buf(),
            project_id: "integrity-test".into(),
            width: 320,
            height: 240,
            fps: 30,
            screen_origin_us: 0,
            encoder_backend: "mf-test".into(),
            segments: committed,
            camera: None,
            mic: None,
            system_audio: None,
        },
        open_default_remuxer().unwrap().as_ref(),
    )
    .err()
    .expect("a gap in the middle must not be concatenated over");
    assert!(err.to_string().contains("screen-seg-000001"), "{err}");
}

/// After a crash only a damaged *tail* may be dropped; a gap in the middle is
/// still an error because it would misalign telemetry.
#[test]
fn recover_tolerates_only_an_unreadable_tail() {
    let remuxer = open_default_remuxer().unwrap();

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let committed = three_committed_segments(root);
    write_session_meta(root);
    corrupt(committed.last().unwrap());
    let recovered = recover_recording(root, remuxer.as_ref()).expect("tail damage is tolerated");
    assert_eq!(recovered.remux.segments_merged, 2);

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let committed = three_committed_segments(root);
    write_session_meta(root);
    corrupt(&committed[1]);
    assert!(
        recover_recording(root, remuxer.as_ref()).err().is_some(),
        "middle gap must fail"
    );
}

/// The camera starts slightly after `t0`; its origin is only known inside the
/// camera worker, so it is persisted next to the segments for crash recovery.
#[test]
fn recover_reads_camera_origin_from_the_camera_sidecar() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    three_committed_segments(root);
    write_session_meta(root);
    std::fs::create_dir_all(root.join("media")).unwrap();
    let mut enc = lumen_media::open_video_encoder(
        &root.join("media/camera.mp4"),
        EncoderConfig {
            width: 320,
            height: 240,
            fps: 25,
            bitrate_bps: 500_000,
        },
        None,
    )
    .unwrap();
    for i in 0..10 {
        enc.write_frame(i * 40_000, &solid_nv12(320, 240, 10))
            .unwrap();
    }
    enc.finalize().unwrap();
    std::fs::write(
        root.join(".recording/camera.json"),
        br#"{"origin_us":123456,"fps":25}"#,
    )
    .unwrap();

    let recovered = recover_recording(root, open_default_remuxer().unwrap().as_ref()).unwrap();
    let camera = recovered
        .ir
        .materials
        .values()
        .find(|m| m.kind == lumen_ir::MaterialKind::CameraVideo)
        .expect("camera material");
    assert_eq!(camera.origin_us.0, 123_456);
}
