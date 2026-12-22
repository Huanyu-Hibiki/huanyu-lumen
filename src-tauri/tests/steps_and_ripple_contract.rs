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
