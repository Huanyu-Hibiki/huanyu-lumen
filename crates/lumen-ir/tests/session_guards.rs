//! `EditorSession` guards (decision I4): dual fingerprints at submit and accept time,
//! subtitle `expected_text` compare-and-swap, zoom validation, wrong-kind refusal.
//! Fixtures: `fixtures/project-v2.json`; expected values are literals.

mod common;

use common::*;
use lumen_ir::{
    AnchorKind, Command, CommitStatus, EditorSession, IrError, Payload, Segment, SegmentAnchor,
    SourceAnchor, TimeUs, TrackKind, ZoomOrigin,
};

#[test]
fn stale_project_fingerprint_is_rejected_and_reports_latest_state() {
    let mut s = session();
    let seen_by_proposer = s.project_fingerprint();
    // The project moves on after the proposer read it.
    s.commit(immediate(rename_step("p1", "用户先改了")))
        .unwrap();

    let mut tx = proposal(vec![split_at(5_000_000)]);
    tx.expected_project = Some(seen_by_proposer.clone());
    let expected_err = IrError::StaleFingerprint {
        expected: seen_by_proposer,
        actual: s.project_fingerprint(),
    };
    assert_eq!(s.validate(&tx).error, Some(expected_err.clone()));
    assert_eq!(s.commit(tx).unwrap_err(), expected_err);
    assert!(
        s.pending_proposal().is_none(),
        "a refused proposal is not staged"
    );
    assert_eq!(track_count(s.ir(), "t_main"), 1);
}

#[test]
fn proposal_fingerprint_is_re_checked_at_accept_time() {
    let mut s = session();
    let staged_against = s.project_fingerprint();
    let mut tx = proposal(vec![split_at(5_000_000)]);
    tx.expected_project = Some(staged_against.clone());
    assert_eq!(s.commit(tx).unwrap().status, CommitStatus::Staged);

    // The user keeps editing while the proposal sits in the review bar.
    s.commit(immediate(rename_step("p1", "审阅期间的编辑")))
        .unwrap();

    assert_eq!(
        s.accept_proposal().unwrap_err(),
        IrError::StaleFingerprint {
            expected: staged_against,
            actual: s.project_fingerprint()
        }
    );
    assert!(
        s.pending_proposal().is_none(),
        "a stale proposal is consumed, not kept"
    );
    assert_eq!(
        track_count(s.ir(), "t_main"),
        1,
        "the stale split must not land"
    );
    assert_eq!(s.undo_depth(), 1, "only the user's own edit is undoable");
}

#[test]
fn context_fingerprint_guard_distinguishes_stale_from_unavailable() {
    let current = ctx("sha256:aaaa");
    let other = ctx("sha256:bbbb");
    let mut tx = proposal(vec![split_at(5_000_000)]);
    tx.expected_context = Some(other.clone());

    // Session without a context fingerprint cannot verify: explicit error, never a pass.
    assert_eq!(
        session().commit(tx.clone()).unwrap_err(),
        IrError::ContextUnavailable {
            expected: other.clone()
        }
    );

    // Session with a different context: stale.
    let mut s = session();
    s.set_context_fingerprint(Some(current.clone()));
    assert_eq!(
        s.commit(tx.clone()).unwrap_err(),
        IrError::StaleContext {
            expected: other.clone(),
            actual: current.clone()
        }
    );

    // Matching context: accepted.
    tx.expected_context = Some(current.clone());
    assert_eq!(s.commit(tx).unwrap().status, CommitStatus::Staged);
    assert_eq!(s.context_fingerprint(), Some(&current));
}

#[test]
fn subtitle_text_compare_and_swap_rejects_moved_text_with_actual_value() {
    let mut s = session();
    let before = s.ir().clone();
    let err = s
        .commit(immediate(Command::SetSubtitleText {
            cue_id: "u1".into(),
            expected_text: Some("提案方当时看到的旧文本".into()),
            new_text: "点击右上角的部署按钮".into(),
        }))
        .unwrap_err();
    assert_eq!(
        err,
        IrError::StaleText {
            cue_id: "u1".into(),
            expected: Some("提案方当时看到的旧文本".into()),
            actual: Some("点击右上角部署按钮".into()),
        }
    );
    assert_eq!(s.ir(), &before);

    // Matching `expected_text` lands the edit.
    s.commit(immediate(Command::SetSubtitleText {
        cue_id: "u1".into(),
        expected_text: Some("点击右上角部署按钮".into()),
        new_text: "点击右上角的部署按钮".into(),
    }))
    .unwrap();
    assert_eq!(subtitle_text(s.ir(), "u1"), "点击右上角的部署按钮");

    // `None` means unconditional: the GUI's own editing path.
    s.commit(immediate(Command::SetSubtitleText {
        cue_id: "u1".into(),
        expected_text: None,
        new_text: "再改一次".into(),
    }))
    .unwrap();
    assert_eq!(subtitle_text(s.ir(), "u1"), "再改一次");

    // Unknown cue.
    assert_eq!(
        s.commit(immediate(Command::SetSubtitleText {
            cue_id: "nope".into(),
            expected_text: None,
            new_text: "x".into(),
        }))
        .unwrap_err(),
        IrError::UnknownSegment {
            segment_id: "nope".into()
        }
    );
}

#[test]
fn set_subtitle_text_clears_stale_words_when_text_diverges() {
    let mut ir = golden();
    ir.track_mut(TrackKind::Subtitle)
        .unwrap()
        .segments
        .push(Segment {
            id: "u_words".into(),
            anchor: SegmentAnchor::Derived {
                anchor: SourceAnchor {
                    kind: AnchorKind::Source,
                    material_id: "m_screen".into(),
                    source: [TimeUs(0), TimeUs(1_000_000)],
                },
            },
            payload: Payload::Subtitle {
                text: "旧文本".into(),
                words: vec![lumen_ir::WordSpan {
                    word: "旧文本".into(),
                    source: [TimeUs(0), TimeUs(1_000_000)],
                    confidence: 0.9,
                    corrected_from: None,
                }],
            },
        });
    let mut s = EditorSession::new(ir);
    s.commit(immediate(Command::SetSubtitleText {
        cue_id: "u_words".into(),
        expected_text: Some("旧文本".into()),
        new_text: "新文本".into(),
    }))
    .unwrap();
    match &s.ir().segment("u_words").unwrap().payload {
        Payload::Subtitle { text, words } => {
            assert_eq!(text, "新文本");
            assert!(
                words.is_empty(),
                "stale words must be cleared on diverging text edit"
            );
        }
        other => panic!("expected subtitle payload, got {other:?}"),
    }
}

#[test]
fn upsert_zoom_replaces_by_id_or_inserts_and_validates() {
    let mut s = session();
    // Replace z1 (same ID) with a manual cue.
    s.commit(proposal(vec![Command::UpsertZoom {
        segment: zoom_cue("z1", [2_000_000, 6_000_000], 2.0, ZoomOrigin::UserManual),
    }]))
    .unwrap();
    s.accept_proposal().unwrap();
    assert_eq!(track_count(s.ir(), "t_zoom"), 1);
    assert_eq!(zoom_scale(s.ir(), "z1"), 2.0);

    // Insert a new ID.
    s.commit(proposal(vec![Command::UpsertZoom {
        segment: zoom_cue("z9", [8_000_000, 9_000_000], 1.5, ZoomOrigin::SemanticAuto),
    }]))
    .unwrap();
    s.accept_proposal().unwrap();
    assert_eq!(track_count(s.ir(), "t_zoom"), 2);

    // Picture-changing: never allowed as Immediate.
    assert_eq!(
        s.commit(immediate(Command::UpsertZoom {
            segment: zoom_cue("z9", [8_000_000, 9_000_000], 1.5, ZoomOrigin::SemanticAuto),
        }))
        .unwrap_err(),
        IrError::ImmediateNotAllowed {
            command: "upsert_zoom"
        }
    );

    // Validation: empty source range and non-magnifying scale are refused.
    assert_eq!(
        s.validate(&proposal(vec![Command::UpsertZoom {
            segment: zoom_cue("z10", [9_000_000, 9_000_000], 1.5, ZoomOrigin::SemanticAuto),
        }]))
        .error,
        Some(IrError::InvalidZoom {
            segment_id: "z10".into(),
            reason: "source range must be non-empty"
        })
    );
    assert_eq!(
        s.validate(&proposal(vec![Command::UpsertZoom {
            segment: zoom_cue("z11", [1_000_000, 2_000_000], 1.0, ZoomOrigin::SemanticAuto),
        }]))
        .error,
        Some(IrError::InvalidZoom {
            segment_id: "z11".into(),
            reason: "scale must be greater than 1.0"
        })
    );
}

#[test]
fn commands_refuse_segments_of_the_wrong_kind() {
    let mut s = session();
    assert_eq!(
        s.commit(immediate(rename_step("z1", "x"))).unwrap_err(),
        IrError::WrongSegmentKind {
            segment_id: "z1".into(),
            expected: "step"
        }
    );
    assert_eq!(
        s.commit(immediate(Command::SetSubtitleText {
            cue_id: "p1".into(),
            expected_text: None,
            new_text: "x".into(),
        }))
        .unwrap_err(),
        IrError::WrongSegmentKind {
            segment_id: "p1".into(),
            expected: "subtitle"
        }
    );
}
