//! Contract tests for Tier 2 annotation track (`Blur`/`Mosaic`/`Highlight`/`Arrow`).

mod common;

use lumen_ir::{
    AnnotationKind, ApplyPolicy, Command, ContextQuery, EditorSession, IrError, TimeUs, TrackKind,
    Transaction, annotation_from_rect, eval_annotations, project_source_to_timeline,
};

fn base_session() -> EditorSession {
    common::session()
}

fn tx(policy: ApplyPolicy, commands: Vec<Command>) -> Transaction {
    Transaction {
        policy,
        expected_project: None,
        expected_context: None,
        summary: "annotation test".into(),
        commands,
    }
}

#[test]
fn upsert_and_delete_annotation_with_undo_redo() {
    let mut session = base_session();
    let seg = annotation_from_rect(
        "ann_1",
        "m_screen",
        [TimeUs(2_000_000), TimeUs(6_000_000)],
        AnnotationKind::Mosaic,
        [0.1, 0.2, 0.3, 0.2],
        "#f59e0b",
        0.7,
    );
    session
        .commit(tx(
            ApplyPolicy::Proposal,
            vec![Command::UpsertAnnotation { segment: seg }],
        ))
        .unwrap();
    session.accept_proposal().unwrap();

    assert_eq!(
        eval_annotations(session.ir(), "m_screen", TimeUs(1_000_000)).len(),
        0
    );
    let active = eval_annotations(session.ir(), "m_screen", TimeUs(4_000_000));
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].kind, AnnotationKind::Mosaic);

    session
        .commit(tx(
            ApplyPolicy::Proposal,
            vec![Command::DeleteSegment {
                segment_id: "ann_1".into(),
            }],
        ))
        .unwrap();
    session.accept_proposal().unwrap();
    assert!(eval_annotations(session.ir(), "m_screen", TimeUs(4_000_000)).is_empty());

    session.undo().unwrap();
    assert_eq!(
        eval_annotations(session.ir(), "m_screen", TimeUs(4_000_000)).len(),
        1
    );
    session.redo().unwrap();
    assert!(eval_annotations(session.ir(), "m_screen", TimeUs(4_000_000)).is_empty());
}

#[test]
fn annotation_rejects_immediate_and_invalid_bounds() {
    let mut session = base_session();
    let good = annotation_from_rect(
        "ann_ok",
        "m_screen",
        [TimeUs(1_000_000), TimeUs(3_000_000)],
        AnnotationKind::Blur,
        [0.2, 0.2, 0.2, 0.2],
        "#38bdf8",
        0.5,
    );
    let err = session
        .commit(tx(
            ApplyPolicy::Immediate,
            vec![Command::UpsertAnnotation { segment: good }],
        ))
        .unwrap_err();
    assert!(
        matches!(err, IrError::ImmediateNotAllowed { .. }),
        "{err:?}"
    );

    let bad_arrow = annotation_from_rect(
        "ann_bad_arrow",
        "m_screen",
        [TimeUs(1_000_000), TimeUs(3_000_000)],
        AnnotationKind::Arrow,
        [0.5, 0.5, 0.501, 0.501],
        "#ef4444",
        0.5,
    );
    let err = session
        .commit(tx(
            ApplyPolicy::Proposal,
            vec![Command::UpsertAnnotation { segment: bad_arrow }],
        ))
        .unwrap_err();
    assert!(matches!(err, IrError::InvalidAnnotation { .. }), "{err:?}");

    let bad_box = annotation_from_rect(
        "ann_bad_box",
        "m_screen",
        [TimeUs(1_000_000), TimeUs(3_000_000)],
        AnnotationKind::Highlight,
        [0.5, 0.5, 0.0, 0.2],
        "#f59e0b",
        0.5,
    );
    let err = session
        .commit(tx(
            ApplyPolicy::Proposal,
            vec![Command::UpsertAnnotation { segment: bad_box }],
        ))
        .unwrap_err();
    assert!(matches!(err, IrError::InvalidAnnotation { .. }), "{err:?}");

    let bad_time = annotation_from_rect(
        "ann_bad_time",
        "m_screen",
        [TimeUs(3_000_000), TimeUs(999_000_000)],
        AnnotationKind::Mosaic,
        [0.1, 0.1, 0.2, 0.2],
        "#f59e0b",
        0.5,
    );
    let err = session
        .commit(tx(
            ApplyPolicy::Proposal,
            vec![Command::UpsertAnnotation { segment: bad_time }],
        ))
        .unwrap_err();
    assert!(matches!(err, IrError::InvalidAnnotation { .. }), "{err:?}");
}

#[test]
fn annotation_source_anchor_survives_split_speed_and_ripple() {
    let mut session = base_session();
    let ann = annotation_from_rect(
        "ann_src",
        "m_screen",
        [TimeUs(10_000_000), TimeUs(14_000_000)],
        AnnotationKind::Arrow,
        [0.1, 0.1, 0.6, 0.4],
        "#ef4444",
        0.8,
    );
    session
        .commit(tx(
            ApplyPolicy::Proposal,
            vec![
                Command::UpsertAnnotation { segment: ann },
                Command::SplitMainAt {
                    timeline_us: TimeUs(6_000_000),
                },
                Command::SetSpeed {
                    segment_id: "s1".into(),
                    speed: 2.0,
                },
            ],
        ))
        .unwrap();
    session.accept_proposal().unwrap();

    // First 6 s played at 2x occupies 3 s; source 10 s -> timeline 7 s.
    let projected =
        project_source_to_timeline(session.ir(), "m_screen", TimeUs(10_000_000)).unwrap();
    assert_eq!(projected.0, 7_000_000);

    // Ripple-delete [0, 2 s] on timeline (first 4 s of source); annotation stays anchored.
    session
        .commit(tx(
            ApplyPolicy::Proposal,
            vec![Command::RippleDeleteRange {
                timeline_range: [TimeUs(0), TimeUs(2_000_000)],
            }],
        ))
        .unwrap();
    session.accept_proposal().unwrap();
    let active = eval_annotations(session.ir(), "m_screen", TimeUs(11_000_000));
    assert_eq!(active.len(), 1);
}

#[test]
fn query_context_projects_annotation_track() {
    let mut session = base_session();
    let ann = annotation_from_rect(
        "ann_ctx",
        "m_screen",
        [TimeUs(2_000_000), TimeUs(5_000_000)],
        AnnotationKind::Highlight,
        [0.2, 0.3, 0.4, 0.25],
        "#22c55e",
        0.6,
    );
    session
        .commit(tx(
            ApplyPolicy::Proposal,
            vec![Command::UpsertAnnotation { segment: ann }],
        ))
        .unwrap();
    session.accept_proposal().unwrap();

    let ctx = session.query_context(ContextQuery {
        timeline_range: Some([TimeUs(1_000_000), TimeUs(3_000_000)]),
    });
    assert!(
        ctx.items
            .iter()
            .any(|item| item.track == TrackKind::Annotation && item.segment_id == "ann_ctx"),
        "expected annotation item in context: {:?}",
        ctx.items
    );
}
