//! Headless contract test for stop-recording → editor handoff (M3-1 slice ⑥):
//! finalized screen-only `.lumenproj` (no `mic.wav`) opens into `TimelineSession`
//! + `PlaybackSession` with smart zoom and steps, then accepts idle OCR enrichment.

#![cfg(any(windows, target_os = "macos"))]

use std::sync::{Arc, Mutex};

use huanyu_lumen_lib::capture_cmds::open_project_into_editor;
use huanyu_lumen_lib::playback::PlaybackSession;
use huanyu_lumen_lib::timeline_session::TimelineSession;
use lumen_capture::{
    CaptureError, FinalizeInput, OcrEngineSeam, SEGMENTS_SUBDIR, SegmentWriterConfig,
    SegmentedScreenWriter, enrich_package_with_ocr, finalize_recording, native_encoder_factory,
};
use lumen_ir::{DirProjectStore, ProjectPackage, ProjectStore};
use lumen_media::{EncoderConfig, open_default_remuxer};

struct FakeOcrEngine;

impl OcrEngineSeam for FakeOcrEngine {
    fn recognize_gray8(
        &self,
        _width: u32,
        _height: u32,
        _gray: &[u8],
    ) -> Result<Vec<String>, CaptureError> {
        Ok(vec!["导出按钮 Settings".into()])
    }
}

fn solid_nv12(width: usize, height: usize, luma: u8) -> Vec<u8> {
    let y_len = width * height;
    let mut buf = vec![128_u8; y_len * 3 / 2];
    buf[..y_len].fill(luma);
    buf
}

#[test]
fn finalized_recording_opens_in_editor_with_smart_zoom_and_ocr_calibration() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cfg = SegmentWriterConfig {
        segments_dir: root.join(SEGMENTS_SUBDIR),
        encoder: EncoderConfig {
            width: 320,
            height: 240,
            fps: 30,
            bitrate_bps: 1_000_000,
        },
        segment_duration_us: 1_000_000,
    };
    let mut writer = SegmentedScreenWriter::new(cfg, native_encoder_factory()).unwrap();
    for _ in 0..30 {
        writer.write_frame(&solid_nv12(320, 240, 140)).unwrap();
    }
    let summary = writer.finish().unwrap();

    std::fs::create_dir_all(root.join("telemetry")).unwrap();
    std::fs::write(
        root.join("telemetry/input.jsonl"),
        concat!(
            r#"{"button":"left","kind":"down","t_us":500000,"u":0.5,"v":0.4}"#,
            "\n",
            r#"{"button":"left","kind":"down","t_us":800000,"u":0.2,"v":0.2}"#,
            "\n"
        ),
    )
    .unwrap();
    std::fs::write(
        root.join("telemetry/semantic.jsonl"),
        concat!(
            r#"{"click_id":"clk_0","container":null,"element":{"name":"Export","rect":[0.4,0.3,0.2,0.15]},"t_us":500000,"tier":"named","trigger":"click","u":0.5,"v":0.4,"vocabulary":["Export"],"window":{"name":"Editor","rect":[0.0,0.0,1.0,1.0]}}"#,
            "\n",
            r#"{"click_id":"clk_1","container":null,"element":null,"t_us":800000,"tier":"unnamed","trigger":"click","u":0.2,"v":0.2,"vocabulary":[],"window":{"name":"Editor","rect":[0.0,0.0,1.0,1.0]}}"#,
            "\n"
        ),
    )
    .unwrap();

    let pkg = finalize_recording(
        &FinalizeInput {
            project_root: root.to_path_buf(),
            project_id: "slice6-handoff".into(),
            width: 320,
            height: 240,
            fps: 30,
            screen_origin_us: 0,
            encoder_backend: summary.backend_label.unwrap_or_else(|| "mf".into()),
            segments: summary.committed,
            camera: None,
            mic: None,
            system_audio: None,
        },
        open_default_remuxer().unwrap().as_ref(),
    )
    .expect("finalize succeeds");

    let timeline: Arc<Mutex<Option<TimelineSession>>> = Arc::new(Mutex::new(None));
    let playback: Arc<Mutex<Option<PlaybackSession>>> = Arc::new(Mutex::new(None));

    // Muted = true so automated test emits zero audible sound.
    let state = open_project_into_editor(&pkg.root, &timeline, &playback, true)
        .expect("open_project_into_editor succeeds");

    let main = state
        .tracks
        .iter()
        .find(|t| t.id == "t_main")
        .expect("t_main present");
    assert!(!main.segments.is_empty());
    let zoom = state
        .tracks
        .iter()
        .find(|t| t.id == "t_zoom")
        .expect("t_zoom present");
    assert!(!zoom.segments.is_empty(), "smart zoom cue derived");
    let step = state
        .tracks
        .iter()
        .find(|t| t.id == "t_step")
        .expect("t_step present");
    assert!(!step.segments.is_empty(), "step cue derived");
    assert!(
        playback.lock().unwrap().is_some(),
        "screen-only recording opens cleanly in PlaybackSession without mic.wav"
    );

    let report = enrich_package_with_ocr(&pkg.root, &FakeOcrEngine, 4, &|| true)
        .expect("ocr enrich")
        .expect("not superseded");
    assert!(report.terms_added >= 2);
    {
        let mut guard = timeline.lock().unwrap();
        let session = guard.as_mut().unwrap();
        assert_eq!(session.root(), pkg.root);
        session.set_context_fingerprint(report.context_fingerprint.clone());
        assert_eq!(
            session.context_fingerprint(),
            Some(report.context_fingerprint)
        );
    }
    ProjectPackage::open_and_verify(&DirProjectStore::open(&pkg.root))
        .expect("package remains valid after ocr enrichment");

    // GUI persistence & non-blocking CLI pending proposal test.
    let fp_before = ProjectPackage::open_and_verify(&DirProjectStore::open(&pkg.root))
        .unwrap()
        .project
        .ir
        .project_fingerprint();
    let tx = lumen_ir::Transaction {
        policy: lumen_ir::ApplyPolicy::Proposal,
        expected_project: Some(fp_before.clone()),
        expected_context: None,
        summary: "agent proposal".into(),
        commands: vec![lumen_ir::Command::SetStepTitle {
            step_id: "p1".into(),
            new_title: "From Agent".into(),
        }],
    };
    let pending = lumen_ir::PendingProposal::new(tx, "0.1.0".into(), 1, fp_before.as_str());
    DirProjectStore::open(&pkg.root)
        .write_pending_proposal(&pending)
        .expect("write pending proposal");
    {
        let mut guard = timeline.lock().unwrap();
        let session = guard.as_mut().unwrap();
        session.stage_pending_from_store().expect("stage pending");
        // Direct GUI edit must NOT be blocked by the staged CLI proposal,
        // and must persist atomically to `project.json`.
        session
            .set_step_title("p1", "From GUI")
            .expect("GUI edit succeeds despite pending proposal");
    }
    let reopened = TimelineSession::open_package(&pkg.root).expect("reopen persisted package");
    let p1_label = reopened
        .state()
        .tracks
        .iter()
        .find(|t| t.kind == "step")
        .unwrap()
        .segments
        .iter()
        .find(|s| s.id == "p1")
        .unwrap()
        .label
        .clone();
    assert_eq!(p1_label, "From GUI");
}
