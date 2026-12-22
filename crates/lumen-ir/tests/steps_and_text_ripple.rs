use std::path::Path;

use lumen_ir::{
    AnchorKind, ApplyPolicy, Command, ContextQuery, DEFAULT_MIN_PAUSE_US, EditorSession, IrError,
    Payload, ProjectIr, Segment, SegmentAnchor, SourceAnchor, TimeUs, TrackKind, Transaction,
    detect_transcript_pauses, export_srt, project_source_to_timeline, timeline_duration,
};

fn load_sample_ir() -> ProjectIr {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.scratch/samples/lumen-sample.lumenproj/project.json");
    let bytes = std::fs::read(&path).expect("sample project.json must exist");
    serde_json::from_slice(&bytes).expect("deserialize sample project.json")
}

fn commit_proposal(session: &mut EditorSession, cmd: Command) {
    session
        .commit(Transaction {
            policy: ApplyPolicy::Proposal,
            expected_project: None,
            expected_context: None,
            summary: cmd.name().into(),
            commands: vec![cmd],
        })
        .expect("stage proposal");
    session.accept_proposal().expect("accept proposal");
}

fn track_media_duration(ir: &ProjectIr, kind: TrackKind) -> i64 {
    ir.track(kind)
        .unwrap()
        .segments
        .iter()
        .map(|s| match &s.anchor {
            SegmentAnchor::Media { source, speed, .. } => {
                (((source[1].0 - source[0].0) as f64) / speed).round() as i64
            }
            SegmentAnchor::Derived { .. } => 0,
        })
        .sum()
}

#[test]
fn delete_transcript_words_ripples_all_media_tracks_and_reprojects_zoom_subtitle_step() {
    let orig = load_sample_ir();
    let mut session = EditorSession::new(orig.clone());

    let immediate = Transaction {
        policy: ApplyPolicy::Immediate,
        expected_project: None,
        expected_context: None,
        summary: "bad".into(),
        commands: vec![Command::DeleteTranscriptWords {
            cue_id: "u2".into(),
            word_indices: vec![2, 3],
        }],
    };
    assert!(matches!(
        session.commit(immediate),
        Err(IrError::ImmediateNotAllowed {
            command: "delete_transcript_words"
        })
    ));

    // Delete "按钮" [10.3s..10.8s] + "部暑" [10.8s..11.3s] = exact 1.0 s excised.
    commit_proposal(
        &mut session,
        Command::DeleteTranscriptWords {
            cue_id: "u2".into(),
            word_indices: vec![2, 3],
        },
    );
    let ir = session.ir();
    assert_eq!(timeline_duration(ir), TimeUs(29_000_000));
    assert_eq!(track_media_duration(ir, TrackKind::MainVideo), 29_000_000);
    assert_eq!(track_media_duration(ir, TrackKind::Camera), 29_000_000);
    assert_eq!(track_media_duration(ir, TrackKind::Audio), 29_000_000);

    let Payload::Subtitle {
        text: left_text, ..
    } = &ir.segment("u2").unwrap().payload
    else {
        panic!("u2 must remain as subtitle");
    };
    let Payload::Subtitle {
        text: right_text, ..
    } = &ir.segment("u2_r").unwrap().payload
    else {
        panic!("u2_r must be created");
    };
    assert_eq!(left_text, "点击Deploy");
    assert_eq!(right_text, "应用吧");
    assert_eq!(
        project_source_to_timeline(ir, "m_mic", TimeUs(11_300_000)),
        Some(TimeUs(10_300_000))
    );

    let srt = export_srt(ir);
    assert!(!srt.contains("按钮") && !srt.contains("部暑"));
    assert!(srt.contains("点击Deploy") && srt.contains("应用吧"));

    // Downstream zoom/subtitle/step shift earlier by exact 1 s; upstream stays put.
    assert_eq!(
        project_source_to_timeline(ir, "m_screen", TimeUs(2_200_000)),
        Some(TimeUs(2_200_000))
    );
    assert_eq!(
        project_source_to_timeline(ir, "m_screen", TimeUs(13_700_000)),
        Some(TimeUs(12_700_000))
    );
    assert_eq!(
        project_source_to_timeline(ir, "m_mic", TimeUs(13_600_000)),
        Some(TimeUs(12_600_000))
    );
    assert_eq!(
        project_source_to_timeline(ir, "m_screen", TimeUs(14_000_000)),
        Some(TimeUs(13_000_000))
    );

    // Single undo restores the entire 30 s IR verbatim.
    session.undo().expect("single undo");
    assert_eq!(session.ir(), &orig);
}

#[test]
fn delete_entire_cue_words_removes_cue_and_ripples_timeline() {
    let mut session = EditorSession::new(load_sample_ir());
    commit_proposal(
        &mut session,
        Command::DeleteTranscriptWords {
            cue_id: "u2".into(),
            word_indices: vec![0, 1, 2, 3, 4, 5],
        },
    );
    let ir = session.ir();
    assert!(ir.segment("u2").is_none());
    assert_eq!(timeline_duration(ir), TimeUs(26_800_000));
    let ctx = session.query_context(ContextQuery::default());
    let z2 = ctx.items.iter().find(|i| i.segment_id == "z2").unwrap();
    let p2 = ctx.items.iter().find(|i| i.segment_id == "p2").unwrap();
    assert!(z2.timeline.is_none());
    assert!(p2.timeline.is_none());
    assert_eq!(
        project_source_to_timeline(ir, "m_mic", TimeUs(13_600_000)),
        Some(TimeUs(10_400_000))
    );
}

#[test]
fn detect_and_delete_transcript_pause_ripples_multi_track_and_reprojects() {
    let mut session = EditorSession::new(load_sample_ir());
    let pauses = detect_transcript_pauses(session.ir(), DEFAULT_MIN_PAUSE_US);
    assert!(
        pauses.iter().any(
            |p| p.timeline_range == [TimeUs(3_600_000), TimeUs(9_200_000)]
                && p.duration_us == TimeUs(5_600_000)
        ),
        "expected 5.6s pause between u1 and u2, got {pauses:?}"
    );

    commit_proposal(
        &mut session,
        Command::RippleDeleteRange {
            timeline_range: [TimeUs(3_600_000), TimeUs(9_200_000)],
        },
    );
    let ir = session.ir();
    assert_eq!(timeline_duration(ir), TimeUs(24_400_000));
    assert_eq!(track_media_duration(ir, TrackKind::Camera), 24_400_000);
    assert_eq!(track_media_duration(ir, TrackKind::Audio), 24_400_000);
    assert_eq!(ir.track(TrackKind::Subtitle).unwrap().segments.len(), 5);
    assert_eq!(
        project_source_to_timeline(ir, "m_mic", TimeUs(9_200_000)),
        Some(TimeUs(3_600_000))
    );
    assert_eq!(
        project_source_to_timeline(ir, "m_screen", TimeUs(10_000_000)),
        Some(TimeUs(4_400_000))
    );
    assert_eq!(
        project_source_to_timeline(ir, "m_screen", TimeUs(9_700_000)),
        Some(TimeUs(4_100_000))
    );
}

#[test]
fn step_upsert_rename_trim_delete_and_validation() {
    let mut session = EditorSession::new(load_sample_ir());

    // Immediate rename works and undoes cleanly.
    session
        .commit(Transaction {
            policy: ApplyPolicy::Immediate,
            expected_project: None,
            expected_context: None,
            summary: "rename step".into(),
            commands: vec![Command::SetStepTitle {
                step_id: "p1".into(),
                new_title: "欢迎页".into(),
            }],
        })
        .expect("immediate rename");
    let Payload::Step { title, .. } = &session.ir().segment("p1").unwrap().payload else {
        panic!("expected step");
    };
    assert_eq!(title, "欢迎页");
    session.undo().expect("undo rename");

    // Insert new step.
    let new_step = Segment {
        id: "p_manual_1".into(),
        anchor: SegmentAnchor::Derived {
            anchor: SourceAnchor {
                kind: AnchorKind::Source,
                material_id: "m_screen".into(),
                source: [TimeUs(1_000_000), TimeUs(2_000_000)],
            },
        },
        payload: Payload::Step {
            title: "简介".into(),
            click_ids: vec![],
        },
    };
    commit_proposal(&mut session, Command::UpsertStep { segment: new_step });
    assert!(session.ir().segment("p_manual_1").is_some());

    // Trim range + reject invalid ranges.
    commit_proposal(
        &mut session,
        Command::SetStepRange {
            step_id: "p_manual_1".into(),
            source: [TimeUs(1_200_000), TimeUs(2_500_000)],
        },
    );
    let bad_range = Transaction {
        policy: ApplyPolicy::Proposal,
        expected_project: None,
        expected_context: None,
        summary: "bad range".into(),
        commands: vec![Command::SetStepRange {
            step_id: "p_manual_1".into(),
            source: [TimeUs(3_000_000), TimeUs(2_000_000)],
        }],
    };
    assert!(matches!(
        session.commit(bad_range),
        Err(IrError::InvalidStep { .. })
    ));

    // Delete step.
    commit_proposal(
        &mut session,
        Command::DeleteSegment {
            segment_id: "p_manual_1".into(),
        },
    );
    assert!(session.ir().segment("p_manual_1").is_none());
}
