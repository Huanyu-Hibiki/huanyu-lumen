//! Subtitle CLI contract (M2-4 slice 3): `lumen subtitles get` dumps the cue
//! track with word-level detail; `lumen subtitles apply` lands text edits
//! through `expected_text` compare-and-swap guards (decision I4), refusing
//! stale text with both sides reported. The synthetic fixture needs no media
//! decoding here — the full context→…→export chain on the real sample is
//! pinned in `full_chain_blackbox.rs`.

mod common;

use std::path::Path;

use common::{SUBTITLE_FIXED_TEXT, SUBTITLE_ID, SUBTITLE_TEXT, error_code, fixture, run_lumen};

#[test]
fn subtitles_get_dumps_cues_with_word_level_detail() {
    let tmp = tempfile::tempdir().unwrap();
    let (proj, _fp, _ctx) = fixture(tmp.path());

    let out_file = tmp.path().join("subs.json");
    let (code, json) = run_lumen(&[
        "subtitles",
        "get",
        &proj,
        "--out",
        out_file.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{json}");
    assert_eq!(json["data"]["cue_count"], 1);
    assert!(json["data"]["context_fingerprint"].is_string());

    let subs: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&out_file).unwrap()).unwrap();
    let cue = &subs["cues"][0];
    assert_eq!(cue["cue_id"], SUBTITLE_ID);
    assert_eq!(cue["text"], SUBTITLE_TEXT);
    assert_eq!(cue["source_us"][0], 200_000);
    assert_eq!(cue["timeline_us"][0], 200_000);
    let words = cue["words"].as_array().unwrap();
    assert_eq!(words.len(), 3);
    assert_eq!(words[1]["word"], "部暑");
    assert_eq!(words[1]["confidence"], 0.62);
    assert_eq!(words[1]["corrected_from"], serde_json::Value::Null);
}

#[test]
fn subtitles_apply_lands_cas_text_edits_and_persists_them() {
    let tmp = tempfile::tempdir().unwrap();
    let (proj, fp, ctx) = fixture(tmp.path());

    // Stale expected_text is refused with the latest text reported back.
    let edits = serde_json::json!({
        "edits": [{
            "cue_id": SUBTITLE_ID,
            "expected_text": "旧的文本",
            "new_text": SUBTITLE_FIXED_TEXT
        }]
    })
    .to_string();
    let edits_path = tmp.path().join("stale.json");
    std::fs::write(&edits_path, edits).unwrap();
    let (code, json) = run_lumen(&["subtitles", "apply", &proj, edits_path.to_str().unwrap()]);
    assert_eq!(code, 1);
    assert_eq!(error_code(&json), "STALE_TEXT");
    assert_eq!(json["error"]["actual"], SUBTITLE_TEXT);
    assert_eq!(json["error"]["expected"], "旧的文本");

    // Correct expected_text lands immediately and persists.
    let edits = serde_json::json!({
        "expected_project": fp,
        "expected_context": ctx,
        "edits": [{
            "cue_id": SUBTITLE_ID,
            "expected_text": SUBTITLE_TEXT,
            "new_text": SUBTITLE_FIXED_TEXT
        }]
    })
    .to_string();
    let edits_path = tmp.path().join("good.json");
    std::fs::write(&edits_path, edits).unwrap();
    let (code, json) = run_lumen(&["subtitles", "apply", &proj, edits_path.to_str().unwrap()]);
    assert_eq!(code, 0, "{json}");
    assert_eq!(json["data"]["status"], "applied");
    assert_eq!(json["data"]["auto_applied"], true);
    assert_eq!(json["data"]["applied"], 1);
    assert_eq!(json["data"]["undo_depth"], 1);

    let ir_text =
        String::from_utf8(std::fs::read(Path::new(&proj).join("project.json")).unwrap()).unwrap();
    assert!(
        ir_text.contains(SUBTITLE_FIXED_TEXT),
        "the edit is persisted"
    );
    // The optional top-level guards were honoured (fp moved by the landing).
    assert_ne!(
        json["data"]["project_fingerprint"].as_str().unwrap(),
        fp.as_str()
    );
}

#[test]
fn subtitles_apply_rejects_unknown_cues_and_bad_files() {
    let tmp = tempfile::tempdir().unwrap();
    let (proj, _fp, _ctx) = fixture(tmp.path());

    let edits = serde_json::json!({
        "edits": [{ "cue_id": "ghost", "new_text": "X" }]
    })
    .to_string();
    let edits_path = tmp.path().join("ghost.json");
    std::fs::write(&edits_path, edits).unwrap();
    let (code, json) = run_lumen(&["subtitles", "apply", &proj, edits_path.to_str().unwrap()]);
    assert_eq!(code, 1);
    assert_eq!(error_code(&json), "INVALID_COMMAND");

    let broken = tmp.path().join("broken.json");
    std::fs::write(&broken, "{not json").unwrap();
    let (code, json) = run_lumen(&["subtitles", "apply", &proj, broken.to_str().unwrap()]);
    assert_eq!(code, 1);
    assert_eq!(error_code(&json), "INVALID_EDITS");
}
