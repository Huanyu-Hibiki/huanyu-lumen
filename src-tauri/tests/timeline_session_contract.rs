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

    // Reorder [s1_r, s1]: SegmentView coordinates must be tight & non-overlapping
    // (s1_r at 0..20s, s1 at 20..30s — catches the closed-interval doubled-width bug).
    let reordered = session
        .move_at_px("s1_r", 500.0, 100.0, 0)
        .expect("reorder s1_r first");
    let main = reordered
        .tracks
        .iter()
        .find(|t| t.kind == "main_video")
        .expect("main_video track view");
    assert_eq!(main.segments.len(), 2);
    assert_eq!(
        (
            main.segments[0].id.as_str(),
            main.segments[0].timeline_x_us,
            main.segments[0].timeline_w_us
        ),
        ("s1_r", 0, 20_000_000)
    );
    assert_eq!(
        (
            main.segments[1].id.as_str(),
            main.segments[1].timeline_x_us,
            main.segments[1].timeline_w_us
        ),
        ("s1", 20_000_000, 10_000_000)
    );

    // Same-position drop must NOT push a no-op entry onto the undo stack.
    let before_undo = session.state().undo_depth;
    session
        .move_at_px("s1_r", 500.0, 100.0, 0)
        .expect("no-op reorder");
    assert_eq!(session.state().undo_depth, before_undo);

    // Non-main track segment ("c1") must be rejected cleanly, never panic!
    assert!(session.move_at_px("c1", 600.0, 100.0, 0).is_err());
}

#[test]
fn open_package_rejects_tampered_manifest_hash() {
    let tmp = std::env::temp_dir().join("lumen-tampered-pkg-test");
    let _ = std::fs::remove_dir_all(&tmp);
    fn copy_dir(src: &std::path::Path, dst: &std::path::Path) {
        std::fs::create_dir_all(dst).expect("mkdir");
        for entry in std::fs::read_dir(src).expect("readdir") {
            let entry = entry.expect("entry");
            let ty = entry.file_type().expect("type");
            let to = dst.join(entry.file_name());
            if ty.is_dir() {
                copy_dir(&entry.path(), &to);
            } else {
                std::fs::copy(entry.path(), to).expect("copy");
            }
        }
    }
    copy_dir(std::path::Path::new(sample_root()), &tmp);
    let manifest_path = tmp.join("manifest.json");
    let tampered = std::fs::read_to_string(&manifest_path)
        .expect("read manifest")
        .replace("sha256:", "sha256:0000");
    std::fs::write(&manifest_path, tampered).expect("write tampered manifest");
    assert!(
        TimelineSession::open_package(&tmp).is_err(),
        "tampered manifest hash must be rejected by open_package"
    );
    let _ = std::fs::remove_dir_all(&tmp);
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

#[test]
fn calibrate_accept_revert_split_and_merge_subtitles_on_sample() {
    let mut session = TimelineSession::open_package(sample_root().as_ref()).expect("open");
    let sem_bytes =
        std::fs::read(std::path::Path::new(sample_root()).join("telemetry/semantic.jsonl"))
            .expect("read semantic.jsonl");

    let (changes, state) = session
        .calibrate_subtitles(&sem_bytes)
        .expect("calibrate sample");
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].original, "部暑");
    assert_eq!(changes[0].replacement, "部署");

    let cue_id = changes[0].cue_id.clone();
    let word_idx = changes[0].word_index;
    let find_cue = |st: &huanyu_lumen_lib::timeline_session::TimelineState, id: &str| {
        st.ir["tracks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["kind"] == "subtitle")
            .unwrap()["segments"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == id)
            .cloned()
            .unwrap()
    };
    let u2 = find_cue(&state, &cue_id);
    assert_eq!(u2["payload"]["words"][word_idx]["word"], "部署");
    assert_eq!(u2["payload"]["words"][word_idx]["corrected_from"], "部暑");

    // Revert restores original ASR word and clears corrected_from.
    let reverted = session
        .resolve_subtitle_correction(&cue_id, word_idx, false)
        .expect("revert");
    let u2_rev = find_cue(&reverted, &cue_id);
    assert_eq!(u2_rev["payload"]["words"][word_idx]["word"], "部暑");
    assert!(u2_rev["payload"]["words"][word_idx]["corrected_from"].is_null());

    // Undo restores the proposed correction; Accept locks it.
    let undone = session.undo().expect("undo revert");
    let u2_undo = find_cue(&undone, &cue_id);
    assert_eq!(
        u2_undo["payload"]["words"][word_idx]["corrected_from"],
        "部暑"
    );
    let accepted = session
        .resolve_subtitle_correction(&cue_id, word_idx, true)
        .expect("accept");
    let u2_acc = find_cue(&accepted, &cue_id);
    assert_eq!(u2_acc["payload"]["words"][word_idx]["word"], "部署");
    assert!(u2_acc["payload"]["words"][word_idx]["corrected_from"].is_null());

    // Split + merge round-trip preserves valid SRT export.
    let s0 = u2_acc["anchor"]["source"][0].as_i64().unwrap();
    let s1 = u2_acc["anchor"]["source"][1].as_i64().unwrap();
    let mid = (s0 + s1) / 2;
    let split = session.split_subtitle(&cue_id, mid).expect("split cue");
    let split_count = split.ir["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["kind"] == "subtitle")
        .unwrap()["segments"]
        .as_array()
        .unwrap()
        .len();
    assert_eq!(split_count, 6);
    let srt_split = lumen_ir::export_srt(&session.ir_snapshot());
    assert!(srt_split.contains("-->"));

    let merged = session
        .merge_subtitles(&cue_id, &format!("{cue_id}_r"))
        .expect("merge cue");
    let merged_count = merged.ir["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["kind"] == "subtitle")
        .unwrap()["segments"]
        .as_array()
        .unwrap()
        .len();
    assert_eq!(merged_count, 5);
}
