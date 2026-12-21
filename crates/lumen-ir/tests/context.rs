//! `query_context`: the read-only view agents and the review bar consume.

use lumen_ir::{
    ContextQuery, EditorSession, ProjectIr, TimeUs, TrackKind, project_source_to_timeline,
};

fn golden() -> ProjectIr {
    let json = include_str!("fixtures/project-v2.json");
    serde_json::from_str(json).expect("architecture §5.2 literal project.json must deserialize")
}

fn ctx(hex: &str) -> lumen_ir::Fingerprint {
    serde_json::from_str(&format!("\"{hex}\"")).unwrap()
}

fn us(values: [i64; 2]) -> [TimeUs; 2] {
    [TimeUs(values[0]), TimeUs(values[1])]
}

#[test]
fn query_context_projects_derived_items_with_fingerprints_and_duration() {
    let mut s = EditorSession::new(golden());
    s.set_context_fingerprint(Some(ctx("sha256:cccc")));

    let full = s.query_context(ContextQuery::default());
    assert_eq!(full.project_fingerprint, s.project_fingerprint());
    assert_eq!(full.context_fingerprint, Some(ctx("sha256:cccc")));
    assert_eq!(full.timeline_duration_us, TimeUs(30_000_000));

    let ids: Vec<&str> = full.items.iter().map(|i| i.segment_id.as_str()).collect();
    assert_eq!(ids, ["z1", "u1", "p1"], "derived items in track order");

    let z = &full.items[0];
    assert_eq!(z.track, TrackKind::Zoom);
    assert_eq!(z.material_id, "m_screen");
    assert_eq!(z.source, us([2_000_000, 6_000_000]));
    assert_eq!(z.timeline, Some(us([2_000_000, 6_000_000])));

    let u = &full.items[1];
    assert_eq!(u.track, TrackKind::Subtitle);
    assert_eq!(u.material_id, "m_mic");
    assert_eq!(u.timeline, Some(us([1_000_000, 4_200_000])));
}

#[test]
fn query_context_range_filter_keeps_intersecting_items() {
    let s = EditorSession::new(golden());
    // z1 [2s, 6s] and p1 [2s, 6s] intersect; u1 ends at 4.2s and does not.
    let window = s.query_context(ContextQuery {
        timeline_range: Some(us([4_500_000, 5_000_000])),
    });
    let ids: Vec<&str> = window.items.iter().map(|i| i.segment_id.as_str()).collect();
    assert_eq!(ids, ["z1", "p1"]);

    let nothing = s.query_context(ContextQuery {
        timeline_range: Some(us([6_500_000, 7_000_000])),
    });
    assert!(nothing.items.is_empty());
}

#[test]
fn query_context_marks_cut_out_anchors_as_absent_from_timeline() {
    let mut s = EditorSession::new(golden());
    // Split at 3s and delete the right half: source [3s, 30s] is gone from the timeline.
    s.commit(
        serde_json::from_str(
            r#"{"policy":"proposal","summary":"cut tail","commands":[
            {"kind":"split_main_at","timeline_us":3000000},
            {"kind":"delete_segment","segment_id":"s1_r"}]}"#,
        )
        .unwrap(),
    )
    .unwrap();
    s.accept_proposal().unwrap();

    let view = s.query_context(ContextQuery::default());
    assert_eq!(view.timeline_duration_us, TimeUs(3_000_000));
    // z1 ends at source 6s, which no longer exists on the timeline.
    assert_eq!(view.items[0].segment_id, "z1");
    assert_eq!(view.items[0].timeline, None);
    // u1 lives on the untouched audio track.
    assert_eq!(view.items[1].timeline, Some(us([1_000_000, 4_200_000])));

    // A range filter never returns cut-out items.
    let window = s.query_context(ContextQuery {
        timeline_range: Some(us([0, 3_000_000])),
    });
    assert_eq!(window.items.len(), 1);
    assert_eq!(window.items[0].segment_id, "u1");

    // Projection and context agree with each other.
    assert_eq!(project_source_to_trajectory(&s), None);
}

fn project_source_to_trajectory(s: &EditorSession) -> Option<TimeUs> {
    project_source_to_timeline(s.ir(), "m_screen", TimeUs(6_000_000))
}
