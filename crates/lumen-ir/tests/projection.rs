//! Projection contract for media tracks. Truth sources: the architecture §5.2 literal
//! JSON (media subset) and hand-derived timeline arithmetic written as literals below.

use lumen_ir::{
    Payload, ProjectIr, SCHEMA_VERSION, Segment, TimeUs, project_source_to_timeline,
    project_timeline_to_source,
};

fn golden_media() -> ProjectIr {
    let json = include_str!("fixtures/project-v2-media.json");
    serde_json::from_str(json).expect("architecture §5.2 media subset must deserialize")
}

#[test]
fn golden_media_subset_parses_as_v2_and_projects_identity() {
    let ir = golden_media();
    assert_eq!(ir.schema_version, SCHEMA_VERSION);
    assert_eq!(ir.materials.len(), 3);
    assert_eq!(ir.tracks.len(), 3);
    // Untouched timeline: source and timeline coordinates coincide on every media track.
    assert_eq!(
        project_source_to_timeline(&ir, "m_screen", TimeUs(12_345_678)),
        Some(TimeUs(12_345_678))
    );
    assert_eq!(
        project_source_to_timeline(&ir, "m_mic", TimeUs(12_345_678)),
        Some(TimeUs(12_345_678))
    );
    assert_eq!(
        project_timeline_to_source(&ir, "m_camera", TimeUs(29_999_999)),
        Some(TimeUs(29_999_999))
    );
}

fn media_segment(id: &str, material_id: &str, source: [i64; 2], speed: f64) -> Segment {
    Segment {
        id: id.into(),
        material_id: material_id.into(),
        source: [TimeUs(source[0]), TimeUs(source[1])],
        speed,
        payload: Payload::Plain,
    }
}

fn main_track_mut(ir: &mut ProjectIr) -> &mut lumen_ir::Track {
    ir.tracks.iter_mut().find(|t| t.id == "t_main").unwrap()
}

// Hand-derived edit of the golden project: keep [0s, 30s] at 1x, cut [30s, 40s),
// keep [40s, 50s] at 2x. Timeline: s1 occupies [0s, 30s), s2 occupies [30s, 35s).
fn cut_and_speed_project() -> ProjectIr {
    let mut ir = golden_media();
    let main = main_track_mut(&mut ir);
    main.segments.push(media_segment(
        "s2",
        "m_screen",
        [40_000_000, 50_000_000],
        2.0,
    ));
    ir
}

#[test]
fn cut_out_region_and_speed_change_reproject_from_literals() {
    let ir = cut_and_speed_project();
    // 45s is 5s into s2; at 2x that is 2.5s of timeline after the 30s of s1 => 32.5s.
    assert_eq!(
        project_source_to_timeline(&ir, "m_screen", TimeUs(45_000_000)),
        Some(TimeUs(32_500_000))
    );
    // 35s lies in the deleted gap and must not appear anywhere on the timeline.
    assert_eq!(
        project_source_to_timeline(&ir, "m_screen", TimeUs(35_000_000)),
        None
    );
    // 33s on the timeline is 3s into s2; at 2x that is 6s of source after 40s => 46s.
    assert_eq!(
        project_timeline_to_source(&ir, "m_screen", TimeUs(33_000_000)),
        Some(TimeUs(46_000_000))
    );
    // The timeline ends at 35s; anything later maps to nothing.
    assert_eq!(
        project_timeline_to_source(&ir, "m_screen", TimeUs(36_000_000)),
        None
    );
    assert_eq!(
        project_timeline_to_source(&ir, "m_screen", TimeUs(-1)),
        None
    );
}

#[test]
fn speed_on_a_preceding_segment_shifts_later_segments() {
    let mut ir = golden_media();
    let main = main_track_mut(&mut ir);
    main.segments[0].speed = 2.0; // [0s, 30s] at 2x now fills only [0s, 15s) of timeline
    main.segments.push(media_segment(
        "s2",
        "m_screen",
        [40_000_000, 50_000_000],
        1.0,
    ));
    // s2 occupies [15s, 25s); 45s is 5s into it => 20s.
    assert_eq!(
        project_source_to_timeline(&ir, "m_screen", TimeUs(45_000_000)),
        Some(TimeUs(20_000_000))
    );
    // 10s of timeline is 20s into the 2x first segment.
    assert_eq!(
        project_timeline_to_source(&ir, "m_screen", TimeUs(10_000_000)),
        Some(TimeUs(20_000_000))
    );
    // Other media tracks are untouched by edits on the main track.
    assert_eq!(
        project_source_to_timeline(&ir, "m_mic", TimeUs(12_345_678)),
        Some(TimeUs(12_345_678))
    );
}
