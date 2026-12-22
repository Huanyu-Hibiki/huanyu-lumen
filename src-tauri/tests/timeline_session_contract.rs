//! Integration contract for TimelineSession on the REAL sample package
//! (fixture discipline: regenerate via `cargo run --release -p xtask --
//! sample gen`).

use huanyu_lumen_lib::timeline_session::TimelineSession;

fn sample_root() -> &'static str {
    concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../.scratch/samples/lumen-sample.lumenproj"
    )
}

#[test]
fn opens_real_sample_package_with_manifest_truth() {
    let session = TimelineSession::open_package(sample_root().as_ref()).expect("open");
    let state = session.state();
    assert_eq!(state.duration_us, 30_000_000, "manifest: 30 s sample");
    let tracks = state.ir["tracks"].as_array().expect("tracks array");
    assert_eq!(
        tracks.len(),
        6,
        "§5.2 layout: main/camera/audio/zoom/sub/step"
    );
}

#[test]
fn split_delete_speed_undo_redo_edit_flow() {
    let mut session = TimelineSession::open_package(sample_root().as_ref()).expect("open");

    // Split at 10 s: main track gains the right half.
    let state = session.split(10_000_000).expect("split");
    assert_eq!(state.duration_us, 30_000_000, "split preserves duration");
    let main = state.ir["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["kind"] == "main_video")
        .expect("main track");
    assert_eq!(main["segments"].as_array().expect("segments").len(), 2);

    // Delete the right half: main track back to one 10 s segment.
    let right_id = main["segments"][1]["id"]
        .as_str()
        .expect("right id")
        .to_owned();
    let state = session.delete(&right_id).expect("delete");
    assert_eq!(
        state.duration_us, 10_000_000,
        "ripple shortens the timeline"
    );

    // Constant speed 2× on the remaining 10 s → 5 s timeline.
    let left_id = state.ir["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["kind"] == "main_video")
        .expect("main track")["segments"][0]["id"]
        .as_str()
        .expect("left id")
        .to_owned();
    let state = session.set_speed(&left_id, 2.0).expect("set speed");
    assert_eq!(state.duration_us, 5_000_000, "10 s @ 2× = 5 s");

    // Undo ×3 walks back to the opened state; redo re-lands the split.
    session.undo().expect("undo speed");
    session.undo().expect("undo delete");
    session.undo().expect("undo split");
    let state = session.state();
    assert_eq!(
        state.duration_us, 30_000_000,
        "three undos restore the open state"
    );
    let state = session.redo().expect("redo split");
    assert_eq!(state.duration_us, 30_000_000, "redo lands the split again");
}

#[test]
fn delete_unknown_segment_is_rejected() {
    let mut session = TimelineSession::open_package(sample_root().as_ref()).expect("open");
    let err = session.delete("nope").expect_err("unknown id rejected");
    assert!(err.to_string().contains("unknown segment"));
}

/// Drag-drop contract (hand-computed at 100 px/s, scroll 0: 1 s = 100 px,
/// 8 px magnet = 80 ms): dropping s1_r at 500 px (5 s) places it BEFORE
/// s1; dropping at 9.96 s snaps to the 10 s boundary and keeps it AFTER
/// s1 (without magnet it would land BEFORE s1).
#[test]
fn move_at_px_derives_index_with_magnet() {
    let mut session = TimelineSession::open_package(sample_root().as_ref()).expect("open");
    session.split(10_000_000).expect("split");

    // Drop at 5 s → before s1 → source 25 s re-projects to 15 s.
    session
        .move_at_px("s1_r", 500.0, 100.0, 0)
        .expect("drop at 5s");
    let proj = session
        .project_source_to_timeline("m_screen", 25_000_000)
        .expect("25s projects");
    assert_eq!(proj, 15_000_000, "reorder re-projects source 25s to 15s");

    // Drop at 9.96 s → 8 px magnet snaps to the 10 s boundary → s1_r
    // moves back AFTER s1.
    session
        .move_at_px("s1_r", 996.0, 100.0, 0)
        .expect("drop at 9.96s");
    let proj = session
        .project_source_to_timeline("m_screen", 25_000_000)
        .expect("25s projects");
    assert_eq!(
        proj, 25_000_000,
        "magnet keeps s1_r after s1 (drop 9.96 s snapped to 10 s)"
    );

    // Drop at 10.04 s → within the boundary too → stays after s1.
    session
        .move_at_px("s1_r", 1004.0, 100.0, 0)
        .expect("drop at 10.04s");
    let proj = session
        .project_source_to_timeline("m_screen", 25_000_000)
        .expect("25s projects");
    assert_eq!(proj, 25_000_000, "magnet restore puts s1_r back after s1");
}

/// Subtitle text edit (IR SetSubtitleText, CAS guard).
#[test]
fn set_subtitle_text_edits_the_cue() {
    let mut session = TimelineSession::open_package(sample_root().as_ref()).expect("open");
    let state = session
        .set_subtitle_text("u1", None, "编辑后的字幕")
        .expect("set subtitle");
    let text = state.ir["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["kind"] == "subtitle")
        .expect("sub track")["segments"][0]["payload"]["text"]
        .as_str()
        .expect("text");
    assert_eq!(text, "编辑后的字幕");
    // Wrong CAS expectation must be rejected.
    let err = session
        .set_subtitle_text("u1", Some("过期文本"), "再次编辑")
        .expect_err("CAS mismatch");
    assert!(
        err.to_string().contains("subtitle")
            || err.to_string().to_lowercase().contains("stale")
            || err.to_string().contains("CAS"),
        "CAS mismatch error: {err}"
    );
}
