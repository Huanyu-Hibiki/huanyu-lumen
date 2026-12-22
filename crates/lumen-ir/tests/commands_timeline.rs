//! Timeline command contract tests (M1-3 slice 1): segment reordering
//! (drag), constant speed, and ripple-delete cascading derived tracks
//! (zoom cues anchored to a deleted segment must not dangle).
//!
//! Independent truth sources: the §5.2 literal fixture (segment IDs and
//! source anchors) and the IR invariants (lib.rs — media tracks are laid
//! out tightly from timeline zero, derived tracks are source-anchored) plus
//! the projection math (`segment_timeline_length = (end-start)/speed`).
//!
//! Catches: dangling derived cues after ripple delete, reorder projection
//! breakage, non-positive speeds, timeline-duration drift.
//! Misses: pixel-level timeline UI (view layer, slice 2), magnet snapping
//! (controller layer, view-independent math).

use lumen_ir::{
    ApplyPolicy, Command, EditorSession, ProjectIr, TimeUs, Transaction, timeline_duration,
};

fn golden() -> ProjectIr {
    serde_json::from_str(include_str!("fixtures/project-v2.json"))
        .expect("architecture §5.2 literal project.json must deserialize")
}

fn commit(session: &mut EditorSession, command: Command) {
    session
        .commit(Transaction {
            policy: ApplyPolicy::Proposal,
            expected_project: None,
            expected_context: None,
            summary: command.name().into(),
            commands: vec![command],
        })
        .expect("stage timeline command");
    session.accept_proposal().expect("apply timeline command");
}

/// Two segments on the main track: split the 30 s s1 at 10 s into
/// `s1` (0–10 s) + `s1_r` (10–30 s), keeping the derived tracks from the
/// §5.2 literal (z1/p1 anchor m_screen 2–6 s, u1 anchors m_mic 1–4.2 s).
fn session_with_two_main_segments() -> EditorSession {
    let mut session = EditorSession::new(golden());
    commit(
        &mut session,
        Command::SplitMainAt {
            timeline_us: TimeUs(10_000_000),
        },
    );
    session
}

fn main_ids(session: &EditorSession) -> Vec<String> {
    session
        .ir()
        .track(lumen_ir::TrackKind::MainVideo)
        .expect("main track")
        .segments
        .iter()
        .map(|s| s.id.clone())
        .collect()
}

#[test]
fn split_main_at_creates_two_tight_segments() {
    let session = session_with_two_main_segments();
    let ids = main_ids(&session);
    assert_eq!(
        ids,
        vec!["s1", "s1_r"],
        "split lays the right half after s1"
    );
    assert_eq!(timeline_duration(session.ir()).0, 30_000_000);
}

#[test]
fn move_segment_reorders_and_reprojects() {
    let mut session = session_with_two_main_segments();
    commit(
        &mut session,
        Command::MoveSegment {
            segment_id: "s1_r".into(),
            to_index: 0,
        },
    );
    assert_eq!(main_ids(&session), vec!["s1_r", "s1"], "drag reorders");
    // Tight layout: total duration unchanged by a reorder.
    assert_eq!(timeline_duration(session.ir()).0, 30_000_000);
    // Projection follows the order: source 25 s (inside s1_r) used to sit at
    // timeline 25 s; after the reorder s1_r opens the timeline → 25 − 10 = 15 s.
    let before = {
        let session = session_with_two_main_segments();
        lumen_ir::project_source_to_timeline(session.ir(), "m_screen", TimeUs(25_000_000))
            .expect("25s projects before reorder")
    };
    assert_eq!(before.0, 25_000_000);
    let after = lumen_ir::project_source_to_timeline(session.ir(), "m_screen", TimeUs(25_000_000))
        .expect("25s projects after reorder");
    assert_eq!(after.0, 15_000_000, "reorder re-projects source 25s to 15s");
}

#[test]
fn move_segment_rejects_out_of_range_index() {
    let mut session = session_with_two_main_segments();
    // Exact boundary `to_index == len` (2) and far-out (7) must both fail without panicking.
    for bad_idx in [2_usize, 7_usize] {
        let result = session.commit(Transaction {
            policy: ApplyPolicy::Proposal,
            expected_project: None,
            expected_context: None,
            summary: "move out of range".into(),
            commands: vec![Command::MoveSegment {
                segment_id: "s1_r".into(),
                to_index: bad_idx,
            }],
        });
        assert!(
            matches!(result, Err(lumen_ir::IrError::InvalidMoveIndex { to_index, .. }) if to_index == bad_idx),
            "to_index {bad_idx} must fail with InvalidMoveIndex"
        );
    }
    // Single-segment camera track: `to_index == 1` must fail cleanly, never panic!
    let single_err = session.commit(Transaction {
        policy: ApplyPolicy::Proposal,
        expected_project: None,
        expected_context: None,
        summary: "move single camera out of range".into(),
        commands: vec![Command::MoveSegment {
            segment_id: "c1".into(),
            to_index: 1,
        }],
    });
    assert!(matches!(
        single_err,
        Err(lumen_ir::IrError::InvalidMoveIndex { to_index: 1, .. })
    ));
}

#[test]
fn set_speed_reprojects_timeline_length() {
    let mut session = session_with_two_main_segments();
    commit(
        &mut session,
        Command::SetSpeed {
            segment_id: "s1".into(),
            speed: 2.0,
        },
    );
    // s1 (0–10 s @ 2×) = 5 s + s1_r (10–30 s @ 1×) = 20 s → 25 s total.
    assert_eq!(timeline_duration(session.ir()).0, 25_000_000);
}

#[test]
fn set_speed_rejects_non_positive_and_non_finite() {
    let mut session = session_with_two_main_segments();
    for bad in [0.0_f64, -1.0, 1e-12, 100.0, f64::NAN, f64::INFINITY] {
        let result = session.commit(Transaction {
            policy: ApplyPolicy::Proposal,
            expected_project: None,
            expected_context: None,
            summary: "bad speed".into(),
            commands: vec![Command::SetSpeed {
                segment_id: "s1".into(),
                speed: bad,
            }],
        });
        // Staging applies the commands onto a scratch clone, so the speed
        // check surfaces at commit time.
        assert!(result.is_err(), "speed {bad} must be rejected");
    }
}

/// Ripple delete keeps derived cues on their tracks (the §5.2/M0-2 design):
/// cues whose anchor range is cut out of the timeline stay tracked and are
/// projected as absent (`timeline: None` via `query_context`), so nothing
/// dangles and nothing is silently lost. This test pins that semantics for
/// the timeline UI: a deleted segment must NOT sweep its zoom/subtitle/step
/// cues away.
#[test]
fn ripple_delete_keeps_derived_cues_marked_absent() {
    use lumen_ir::ContextQuery;
    let mut session = EditorSession::new(golden());
    commit(
        &mut session,
        Command::SplitMainAt {
            timeline_us: TimeUs(3_000_000),
        },
    );
    commit(
        &mut session,
        Command::DeleteSegment {
            segment_id: "s1_r".into(),
        },
    );

    let ir = session.ir();
    for kind in [
        lumen_ir::TrackKind::Zoom,
        lumen_ir::TrackKind::Subtitle,
        lumen_ir::TrackKind::Step,
    ] {
        let track = ir.track(kind).expect("derived track");
        assert!(
            !track.segments.is_empty(),
            "{kind:?} cues survive the ripple delete"
        );
    }
    // Cut-out anchors are projected as absent from the timeline…
    let view = session.query_context(ContextQuery::default());
    let z1 = view
        .items
        .iter()
        .find(|i| i.segment_id == "z1")
        .expect("z1 kept on the zoom track");
    assert_eq!(z1.timeline, None, "z1 anchor 2–6 s is cut out at 3 s");
    // …while the audio-backed subtitle stays fully on the timeline.
    let u1 = view
        .items
        .iter()
        .find(|i| i.segment_id == "u1")
        .expect("u1 kept");
    assert!(u1.timeline.is_some(), "u1 anchors the untouched mic track");
    assert_eq!(timeline_duration(ir).0, 3_000_000);
}
