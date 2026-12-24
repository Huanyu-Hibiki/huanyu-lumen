use huanyu_lumen_lib::timeline_session::TimelineSession;
use lumen_ir::TimeUs;

fn sample_root() -> &'static str {
    concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../.scratch/samples/lumen-sample.lumenproj"
    )
}

#[test]
fn step_labels_pauses_and_transcript_linked_ripple_work_on_sample() {
    let mut session = TimelineSession::open_package(sample_root().as_ref()).expect("open sample");
    let st = session.state();

    let step_track = st
        .tracks
        .iter()
        .find(|t| t.kind == "step")
        .expect("step track");
    let labels: Vec<&str> = step_track
        .segments
        .iter()
        .map(|s| s.label.as_str())
        .collect();
    assert!(labels.contains(&"Start") && labels.contains(&"Deploy") && labels.contains(&"Filter"));
    assert!(
        st.pauses
            .iter()
            .any(|p| p.timeline_range == [TimeUs(3_600_000), TimeUs(9_200_000)]),
        "expected 5.6s pause in TimelineState: {:?}",
        st.pauses
    );

    // Rename step + undo.
    let renamed = session.set_step_title("p1", "开场").expect("rename p1");
    let p1 = renamed
        .tracks
        .iter()
        .find(|t| t.kind == "step")
        .unwrap()
        .segments
        .iter()
        .find(|s| s.id == "p1")
        .unwrap();
    assert_eq!(p1.label, "开场");
    session.undo().expect("undo rename");

    // Word-deletion linked ripple cuts 1.0 s across all tracks and shifts downstream derived cues.
    let cut = session
        .delete_transcript_words("u2", vec![2, 3])
        .expect("delete u2 words 2..=3");
    assert_eq!(cut.duration_us, 29_000_000);
    assert_eq!(
        session.project_source_to_timeline("m_screen", 14_000_000),
        Some(13_000_000)
    );
    assert_eq!(
        session.project_source_to_timeline("m_screen", 13_700_000),
        Some(12_700_000)
    );
    assert_eq!(
        session.project_source_to_timeline("m_mic", 13_600_000),
        Some(12_600_000)
    );
    let restored = session.undo().expect("single undo");
    assert_eq!(restored.duration_us, 30_000_000);

    // Pause-cut ripple removes [3.6s..9.2s] (5.6 s).
    let paused_cut = session
        .ripple_delete_range(3_600_000, 9_200_000)
        .expect("cut pause");
    assert_eq!(paused_cut.duration_us, 24_400_000);
    assert_eq!(
        session.project_source_to_timeline("m_screen", 10_000_000),
        Some(4_400_000)
    );
}

#[test]
fn annotation_add_update_undo_redo_and_delete_roundtrip() {
    let mut session = TimelineSession::open_package(sample_root().as_ref()).expect("open sample");
    let (id, added) = session
        .add_annotation_returning_id(
            1_000_000,
            4_000_000,
            lumen_ir::AnnotationKind::Highlight,
            [0.15, 0.20, 0.30, 0.25],
            "#22c55e",
            0.45,
        )
        .expect("add annotation");
    assert!(
        added
            .tracks
            .iter()
            .find(|t| t.kind == "annotation")
            .unwrap()
            .segments
            .iter()
            .any(|s| s.id == id)
    );

    session
        .update_annotation(
            &id,
            Some([0.25, 0.30, 0.40, 0.20]),
            Some("#ef4444"),
            Some(0.72),
        )
        .expect("update annotation");
    let snap = session.ir_snapshot();
    let seg = snap
        .track(lumen_ir::TrackKind::Annotation)
        .unwrap()
        .segments
        .iter()
        .find(|s| s.id == id)
        .expect("updated annotation present");
    match &seg.payload {
        lumen_ir::Payload::Annotation {
            rect,
            color,
            strength,
            ..
        } => {
            assert!((rect[0] - 0.25).abs() < 1e-4 && (rect[2] - 0.40).abs() < 1e-4);
            assert_eq!(color, "#ef4444");
            assert!((strength - 0.72).abs() < 1e-4);
        }
        other => panic!("unexpected payload: {other:?}"),
    }

    // Color-only update keeps rect untouched.
    session
        .update_annotation(&id, None, Some("#38bdf8"), None)
        .expect("recolor annotation");
    let snap = session.ir_snapshot();
    let seg = snap
        .track(lumen_ir::TrackKind::Annotation)
        .unwrap()
        .segments
        .iter()
        .find(|s| s.id == id)
        .unwrap();
    match &seg.payload {
        lumen_ir::Payload::Annotation {
            rect,
            color,
            strength,
            ..
        } => {
            assert!((rect[0] - 0.25).abs() < 1e-4 && (rect[2] - 0.40).abs() < 1e-4);
            assert_eq!(color, "#38bdf8");
            assert!((strength - 0.72).abs() < 1e-4);
        }
        other => panic!("unexpected payload: {other:?}"),
    }

    // Undo reverts color-only update, then redo restores it.
    session.undo().expect("undo color");
    let snap = session.ir_snapshot();
    let seg = snap
        .track(lumen_ir::TrackKind::Annotation)
        .unwrap()
        .segments
        .iter()
        .find(|s| s.id == id)
        .unwrap();
    assert!(matches!(
        &seg.payload,
        lumen_ir::Payload::Annotation { color, .. } if color == "#ef4444"
    ));
    session.redo().expect("redo color");
    let snap = session.ir_snapshot();
    let seg = snap
        .track(lumen_ir::TrackKind::Annotation)
        .unwrap()
        .segments
        .iter()
        .find(|s| s.id == id)
        .unwrap();
    assert!(matches!(
        &seg.payload,
        lumen_ir::Payload::Annotation { color, .. } if color == "#38bdf8"
    ));

    session.delete(&id).expect("delete annotation");
    let snap = session.ir_snapshot();
    assert!(
        snap.track(lumen_ir::TrackKind::Annotation)
            .is_none_or(|t| t.segments.iter().all(|s| s.id != id))
    );
}
