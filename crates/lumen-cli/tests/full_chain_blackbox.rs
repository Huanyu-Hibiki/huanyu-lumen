//! The M2-4 Test Seam, end to end, black-box: `context → plan validate →
//! plan submit → frame → export`, plus both stale rejections (double
//! fingerprint, `expected_text`) and the one-step undo restore. The App-side
//! accept between `plan submit` and the downstream read-only steps is
//! simulated in-process through the same `EditorSession` entry points the
//! review bar uses (the bar itself is pinned in
//! `src-tauri/tests/review_bar_contract.rs`).

mod common;

use std::path::{Path, PathBuf};

use common::{error_code, run_lumen};

fn sample_copy(tmp: &Path) -> String {
    let root = tmp.join("chain.lumenproj");
    copy_dir(
        &PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../.scratch/samples/lumen-sample.lumenproj"
        )),
        &root,
    );
    root.to_str().unwrap().to_owned()
}

fn copy_dir(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).expect("create dst");
    for entry in std::fs::read_dir(src).expect("read src") {
        let entry = entry.expect("entry");
        let ty = entry.file_type().expect("file type");
        let target = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).expect("copy file");
        }
    }
}

fn run_expect_ok(args: &[&str]) -> serde_json::Value {
    let (code, json) = run_lumen(args);
    assert_eq!(code, 0, "{json}");
    json["data"].clone()
}

/// Simulates the App review bar: stage the package's pending proposal into a
/// fresh session, accept it (one undo step), persist and clear the file.
/// Mirrors `TimelineSession::accept_pending` (see review_bar_contract.rs).
/// Returns the session so the one-step undo can be exercised later.
fn simulate_review_bar_accept(root: &Path) -> lumen_ir::EditorSession {
    use lumen_ir::{DirProjectStore, EditorSession, ProjectPackage, ProjectStore};

    let store = DirProjectStore::open(root);
    let pending = store
        .read_pending_proposal()
        .expect("read pending")
        .expect("a proposal is staged");
    let pkg = ProjectPackage::open_and_verify(&store).expect("open");
    let ctx_fp = pkg.project.context_fingerprint();
    let mut session = EditorSession::new(pkg.project.ir);
    session.set_context_fingerprint(Some(ctx_fp));
    session
        .commit(pending.transaction)
        .expect("stage into session");
    let receipt = session.accept_proposal().expect("accept");
    assert_eq!(receipt.undo_depth, 1, "the accept is exactly one undo step");

    let mut store = DirProjectStore::open(root);
    store.save(session.ir()).expect("persist");
    store.delete_pending_proposal().expect("clear pending");
    session
}

#[test]
fn full_chain_context_validate_submit_accept_frame_export_with_stale_refusals_and_undo() {
    let tmp = tempfile::tempdir().unwrap();
    let proj = sample_copy(tmp.path());

    // 1. context: the agent's read-only snapshot carries both fingerprints.
    let ctx_file = tmp.path().join("01-context.json");
    let ctx = run_expect_ok(&["context", &proj, "--out", ctx_file.to_str().unwrap()]);
    let project_fp = ctx["project_fingerprint"].as_str().unwrap().to_owned();
    let context_fp = ctx["context_fingerprint"].as_str().unwrap().to_owned();

    // 2. plan validate: fresh guards pass; both stale guards are refused.
    let plan = serde_json::json!({
        "policy": "proposal",
        "expected_project": project_fp,
        "expected_context": context_fp,
        "summary": "cut the 3.6–9.2 s pause",
        "commands": [{ "kind": "ripple_delete_range", "timeline_range": [3_600_000, 9_200_000] }]
    })
    .to_string();
    let plan_path = tmp.path().join("02-plan.json");
    std::fs::write(&plan_path, &plan).unwrap();
    let ok = run_expect_ok(&["plan", "validate", &proj, plan_path.to_str().unwrap()]);
    assert_eq!(ok["valid"], true);

    let stale_project = common::valid_plan_json(&project_fp, &context_fp).replacen(
        &project_fp[0..24],
        "sha256:deadbeefdeadbeef",
        1,
    );
    let stale_path = tmp.path().join("stale-project.json");
    std::fs::write(&stale_path, stale_project).unwrap();
    let (code, json) = run_lumen(&["plan", "validate", &proj, stale_path.to_str().unwrap()]);
    assert_eq!(code, 1);
    assert_eq!(error_code(&json), "STALE_PROJECT_FINGERPRINT");

    let stale_ctx = common::valid_plan_json(&project_fp, &context_fp).replacen(
        &context_fp[0..24],
        "sha256:deadbeefdeadbeef",
        1,
    );
    let stale_path = tmp.path().join("stale-context.json");
    std::fs::write(&stale_path, stale_ctx).unwrap();
    let (code, json) = run_lumen(&["plan", "validate", &proj, stale_path.to_str().unwrap()]);
    assert_eq!(code, 1);
    assert_eq!(error_code(&json), "STALE_CONTEXT_FINGERPRINT");

    // 3. Stale `expected_text` CAS refusal on an immediate text edit. The
    // sample's u2 cue carries the mis-transcribed "部暑" — fix it via CAS.
    const U2: &str = "u2";
    const U2_OLD: &str = "点击Deploy按钮部暑应用吧";
    const U2_NEW: &str = "点击Deploy按钮部署应用吧";
    let stale_text = serde_json::json!({
        "policy": "immediate",
        "summary": "fix typo",
        "commands": [{
            "kind": "set_subtitle_text",
            "cue_id": U2,
            "expected_text": "旧的文本",
            "new_text": U2_NEW
        }]
    })
    .to_string();
    let stale_text_path = tmp.path().join("03-stale-text.json");
    std::fs::write(&stale_text_path, stale_text).unwrap();
    let (code, json) = run_lumen(&["plan", "submit", &proj, stale_text_path.to_str().unwrap()]);
    assert_eq!(code, 1);
    assert_eq!(error_code(&json), "STALE_TEXT");
    assert_eq!(json["error"]["actual"], U2_OLD);

    // The corrected CAS edit lands immediately and persists.
    let good_text = serde_json::json!({
        "policy": "immediate",
        "summary": "fix typo",
        "commands": [{
            "kind": "set_subtitle_text",
            "cue_id": U2,
            "expected_text": U2_OLD,
            "new_text": U2_NEW
        }]
    })
    .to_string();
    let good_text_path = tmp.path().join("04-text.json");
    std::fs::write(&good_text_path, good_text).unwrap();
    let applied = run_expect_ok(&["plan", "submit", &proj, good_text_path.to_str().unwrap()]);
    assert_eq!(applied["status"], "applied");

    // 4. plan submit stages exactly one pending proposal. The text landing
    // moved the project fingerprint, so the agent re-takes context and
    // rebuilds the plan against the fresh state (as the SKILL prescribes).
    let ctx2 = run_expect_ok(&[
        "context",
        &proj,
        "--out",
        tmp.path().join("ctx2.json").to_str().unwrap(),
    ]);
    let project_fp2 = ctx2["project_fingerprint"].as_str().unwrap().to_owned();
    assert_ne!(
        project_fp2, project_fp,
        "the text landing moved the project"
    );
    assert_eq!(ctx2["context_fingerprint"].as_str().unwrap(), context_fp);
    let plan2 = serde_json::json!({
        "policy": "proposal",
        "expected_project": project_fp2,
        "expected_context": context_fp,
        "summary": "cut the 3.6–9.2 s pause and trim to 2 s around the splice",
        "commands": [
            { "kind": "ripple_delete_range", "timeline_range": [3_600_000, 9_200_000] },
            { "kind": "ripple_delete_range", "timeline_range": [4_600_000, 24_400_000] },
            { "kind": "ripple_delete_range", "timeline_range": [0, 2_600_000] }
        ]
    })
    .to_string();
    let plan_path = tmp.path().join("04-plan.json");
    std::fs::write(&plan_path, &plan2).unwrap();
    let ok = run_expect_ok(&["plan", "validate", &proj, plan_path.to_str().unwrap()]);
    assert_eq!(ok["valid"], true);
    let submitted = run_expect_ok(&["plan", "submit", &proj, plan_path.to_str().unwrap()]);
    assert_eq!(submitted["status"], "staged");
    let again_path = tmp.path().join("05-plan-again.json");
    std::fs::write(&again_path, &plan2).unwrap();
    let (code, json) = run_lumen(&["plan", "submit", &proj, again_path.to_str().unwrap()]);
    assert_eq!(code, 1);
    assert_eq!(error_code(&json), "PROPOSAL_PENDING");

    // 5. The user accepts in the review bar; one undo step; persisted.
    let mut session = simulate_review_bar_accept(Path::new(&proj));
    let (_, ctx_json) = run_lumen(&["context", &proj]);
    assert!(
        ctx_json["data"]["pending"].is_null(),
        "the staging file is cleared"
    );

    // 6. frame: post-cut timeline view renders through the shared composer.
    // After cutting [3.6, 9.2) s and trimming to [2.6, 3.6) + [9.2, 10.2), the
    // timeline is 2.0 s with the splice at 1.0 s; 1.5 s is past the splice.
    let frame_png = tmp.path().join("06-frame-1500.png");
    let frame = run_expect_ok(&[
        "frame",
        &proj,
        "--output-ms",
        "1500",
        "--out",
        frame_png.to_str().unwrap(),
    ]);
    assert_eq!(frame["width"], 1920);
    let png = std::fs::read(&frame_png).unwrap();
    assert_eq!(&png[0..8], b"\x89PNG\r\n\x1a\n");

    // 7. export: the ripple cuts are visible in the exported duration.
    let mp4 = tmp.path().join("07-out.mp4");
    let export = run_expect_ok(&["export", &proj, "--out", mp4.to_str().unwrap()]);
    assert_eq!(export["duration_us"], 2_000_000);
    let mp4_bytes = std::fs::read(&mp4).unwrap();
    assert_eq!(&mp4_bytes[4..8], b"ftyp");

    // 8. One-step undo — in the session that accepted, as Ctrl+Z does —
    // restores the pre-accept project: the pause is back.
    {
        use lumen_ir::{DirProjectStore, ProjectStore};
        session.undo().expect("undo");
        let mut store = DirProjectStore::open(Path::new(&proj));
        store.save(session.ir()).expect("persist undo");
    }
    let after_undo = run_expect_ok(&["context", &proj]);
    assert_eq!(after_undo["timeline_duration_us"], 30_000_000);
    // The immediate text edit was a separate landing and survives the undo.
    let subs_file = tmp.path().join("08-subs.json");
    run_expect_ok(&[
        "subtitles",
        "get",
        &proj,
        "--out",
        subs_file.to_str().unwrap(),
    ]);
    let subs: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&subs_file).unwrap()).unwrap();
    let cue = subs["cues"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["cue_id"] == "u2")
        .expect("u2 present");
    assert_eq!(cue["text"], "点击Deploy按钮部署应用吧");
}
