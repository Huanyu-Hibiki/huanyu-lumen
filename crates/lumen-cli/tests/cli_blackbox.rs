//! Black-box CLI integration tests (M2-4 Test Seam): every case drives the
//! `lumen` binary as a separate process and reads only its JSON envelope, so
//! the contract an external Agent/Harness sees is exactly what is tested.
//! The App-side accept flow is pinned separately as a library-level test.

mod common;

use std::path::Path;

use common::{
    STEP_ID, SUBTITLE_FIXED_TEXT, SUBTITLE_ID, SUBTITLE_TEXT, context_fingerprint_of, error_code,
    fixture, run_lumen,
};

// ---------------------------------------------------------------- status

#[test]
fn status_reports_cli_identity_and_capabilities() {
    let (code, json) = run_lumen(&["status"]);
    assert_eq!(code, 0);
    assert_eq!(json["ok"], true);
    assert_eq!(json["data"]["cli"]["name"], "lumen");
    assert!(
        json["data"]["cli"]["version"]
            .as_str()
            .is_some_and(|v| !v.is_empty()),
        "cli version must be reported"
    );
    assert_eq!(json["data"]["capabilities"]["context"], true);
    assert_eq!(json["data"]["capabilities"]["plan_validate"], true);
    assert_eq!(json["data"]["capabilities"]["plan_submit"], true);
    assert_eq!(
        json["data"]["capabilities"]["undo"], false,
        "undo is an App-session capability, never a headless one"
    );
}

// ---------------------------------------------------------------- context

#[test]
fn context_returns_fingerprints_items_and_writes_out_file() {
    let tmp = tempfile::tempdir().unwrap();
    let (proj, _fp, ctx) = fixture(tmp.path());
    let out_file = tmp.path().join("ctx.json");

    let (code, json) = run_lumen(&["context", &proj, "--out", out_file.to_str().unwrap()]);
    assert_eq!(code, 0);
    assert_eq!(
        json["data"]["context_fingerprint"].as_str(),
        Some(ctx.as_str())
    );
    assert!(
        json["data"]["item_count"].as_u64().is_some_and(|n| n >= 2),
        "subtitle + step items must be reported"
    );
    assert_eq!(json["data"]["timeline_duration_us"], 2_000_000);
    assert_eq!(json["data"]["pending"], serde_json::Value::Null);

    let ctx_json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&out_file).unwrap()).unwrap();
    assert!(ctx_json["project_fingerprint"].is_string());
    let items = ctx_json["items"].as_array().unwrap();
    let sub = items
        .iter()
        .find(|i| i["segment_id"] == SUBTITLE_ID)
        .expect("subtitle item present");
    assert_eq!(sub["payload"]["text"], SUBTITLE_TEXT);
    assert_eq!(sub["payload"]["words"].as_array().unwrap().len(), 3);
    let step = items
        .iter()
        .find(|i| i["segment_id"] == STEP_ID)
        .expect("step item present");
    assert_eq!(step["payload"]["title"], "Start");
}

// ---------------------------------------------------------------- plan validate

#[test]
fn plan_validate_accepts_a_fresh_plan_and_rejects_stale_guards() {
    let tmp = tempfile::tempdir().unwrap();
    let (proj, fp, ctx) = fixture(tmp.path());

    let plan = tmp.path().join("plan.json");
    std::fs::write(&plan, common::valid_plan_json(&fp, &ctx)).unwrap();

    let (code, json) = run_lumen(&["plan", "validate", &proj, plan.to_str().unwrap()]);
    assert_eq!(code, 0, "fresh fingerprints must validate: {json}");
    assert_eq!(json["data"]["valid"], true);

    // Stale project fingerprint.
    let mut stale = common::valid_plan_json(&fp, &ctx);
    stale = stale.replacen(&fp[0..24], "sha256:deadbeefdeadbeef", 1);
    let stale_plan = tmp.path().join("stale-project.json");
    std::fs::write(&stale_plan, stale).unwrap();
    let (code, json) = run_lumen(&["plan", "validate", &proj, stale_plan.to_str().unwrap()]);
    assert_eq!(code, 1);
    assert_eq!(error_code(&json), "STALE_PROJECT_FINGERPRINT");

    // Stale context fingerprint.
    let stale_ctx =
        common::valid_plan_json(&fp, &ctx).replacen(&ctx[0..24], "sha256:deadbeefdeadbeef", 1);
    let stale_ctx_plan = tmp.path().join("stale-context.json");
    std::fs::write(&stale_ctx_plan, stale_ctx).unwrap();
    let (code, json) = run_lumen(&["plan", "validate", &proj, stale_ctx_plan.to_str().unwrap()]);
    assert_eq!(code, 1);
    assert_eq!(error_code(&json), "STALE_CONTEXT_FINGERPRINT");
}

// ---------------------------------------------------------------- plan submit

#[test]
fn plan_submit_stages_exactly_one_pending_proposal_and_refuses_a_second() {
    let tmp = tempfile::tempdir().unwrap();
    let (proj, fp, ctx) = fixture(tmp.path());
    let plan = tmp.path().join("plan.json");
    std::fs::write(&plan, common::valid_plan_json(&fp, &ctx)).unwrap();

    let (code, json) = run_lumen(&["plan", "submit", &proj, plan.to_str().unwrap()]);
    assert_eq!(code, 0, "first submit stages: {json}");
    assert_eq!(json["data"]["status"], "staged");
    assert_eq!(json["data"]["auto_applied"], false);
    let proposal_id = json["data"]["proposal_id"].as_str().expect("proposal_id");
    assert!(proposal_id.starts_with("p_"));

    // The pending proposal is staged inside the package, survives process exit.
    assert!(Path::new(&proj).join("proposal/pending.json").exists());
    let (_, ctx_json) = run_lumen(&["context", &proj]);
    assert_eq!(
        ctx_json["data"]["pending"]["proposal_id"],
        *proposal_id.to_string()
    );

    // A second submit is refused while one is pending.
    let plan2 = tmp.path().join("plan2.json");
    std::fs::write(&plan2, common::valid_plan_json(&fp, &ctx)).unwrap();
    let (code, json) = run_lumen(&["plan", "submit", &proj, plan2.to_str().unwrap()]);
    assert_eq!(code, 1);
    assert_eq!(error_code(&json), "PROPOSAL_PENDING");
}

#[test]
fn plan_submit_with_stale_fingerprint_is_refused_without_staging() {
    let tmp = tempfile::tempdir().unwrap();
    let (proj, fp, ctx) = fixture(tmp.path());
    let stale =
        common::valid_plan_json(&fp, &ctx).replacen(&fp[0..24], "sha256:deadbeefdeadbeef", 1);
    let plan = tmp.path().join("stale.json");
    std::fs::write(&plan, stale).unwrap();

    let (code, json) = run_lumen(&["plan", "submit", &proj, plan.to_str().unwrap()]);
    assert_eq!(code, 1);
    assert_eq!(error_code(&json), "STALE_PROJECT_FINGERPRINT");
    assert!(
        !Path::new(&proj).join("proposal/pending.json").exists(),
        "a refused proposal must never be staged"
    );
}

#[test]
fn plan_submit_rejects_commands_that_do_not_validate() {
    let tmp = tempfile::tempdir().unwrap();
    let (proj, fp, ctx) = fixture(tmp.path());
    let plan_json = serde_json::json!({
        "policy": "proposal",
        "expected_project": fp,
        "expected_context": ctx,
        "summary": "unknown segment",
        "commands": [
            { "kind": "set_step_title", "step_id": "ghost", "new_title": "X" }
        ]
    })
    .to_string();
    let plan = tmp.path().join("bad.json");
    std::fs::write(&plan, plan_json).unwrap();

    let (code, json) = run_lumen(&["plan", "submit", &proj, plan.to_str().unwrap()]);
    assert_eq!(code, 1);
    assert_eq!(error_code(&json), "INVALID_COMMAND");
}

// ---------------------------------------------------------------- undo contract

#[test]
fn headless_undo_is_not_a_cli_capability() {
    let tmp = tempfile::tempdir().unwrap();
    let (proj, _fp, _ctx) = fixture(tmp.path());
    // The undo stack lives in the session that landed an edit (App or MCP
    // daemon). A stateless `lumen undo` would silently lie, so it is refused.
    let (code, json) = run_lumen(&["undo", &proj]);
    assert_eq!(code, 1);
    assert_eq!(error_code(&json), "USAGE");
}

// ---------------------------------------------------------------- App accept flow (library level)

#[test]
fn app_accept_flow_lands_one_undo_step_and_one_undo_restores_everything() {
    use lumen_cli::run;
    use lumen_ir::{DirProjectStore, EditorSession, ProjectPackage, ProjectStore};

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("proj.lumenproj");
    let (fp_before, _) = common::write_package(&root);
    let ctx_fp = context_fingerprint_of(&root);
    let proj = root.to_str().unwrap();

    // 1. CLI stages a proposal (separate process semantics).
    let plan = serde_json::json!({
        "policy": "proposal",
        "expected_project": fp_before.to_string(),
        "expected_context": ctx_fp.to_string(),
        "summary": "rename step p1",
        "commands": [{ "kind": "set_step_title", "step_id": STEP_ID, "new_title": "Renamed" }]
    })
    .to_string();
    let plan_path = tmp.path().join("plan.json");
    std::fs::write(&plan_path, plan).unwrap();
    let result = run(&[
        "plan".into(),
        "submit".into(),
        proj.into(),
        plan_path.to_str().unwrap().into(),
    ])
    .expect("submit");
    assert_eq!(result["status"], "staged");

    // 2. The App opens the package, sees the pending proposal and stages it.
    let store = DirProjectStore::open(&root);
    let pending = store
        .read_pending_proposal()
        .expect("read pending")
        .expect("pending proposal staged by the CLI");
    let pkg = ProjectPackage::open_and_verify(&store).expect("open");
    let ctx_fp = pkg.project.context_fingerprint();
    let ir = pkg.project.ir;
    let mut session = EditorSession::new(ir);
    session.set_context_fingerprint(Some(ctx_fp));
    let staged = session
        .commit(pending.transaction.clone())
        .expect("stage into session");
    assert_eq!(lumen_ir::CommitStatus::Staged, staged.status);

    // 3. The user accepts in the review bar: one atomic landing + persist + clear.
    let receipt = session.accept_proposal().expect("accept");
    assert_eq!(receipt.undo_depth, 1, "the accept is exactly one undo step");
    let mut store = DirProjectStore::open(&root);
    store.save(session.ir()).expect("persist");
    store.delete_pending_proposal().expect("clear pending");

    // 4. Reopen: the edit landed, fingerprints moved, pending is gone.
    let store = DirProjectStore::open(&root);
    let pkg = ProjectPackage::open_and_verify(&store).expect("reopen");
    let fp_after = pkg.project.ir.project_fingerprint();
    assert_ne!(fp_before, fp_after, "the accepted edit changed the project");
    assert!(store.read_pending_proposal().expect("read").is_none());
    let renamed = pkg
        .project
        .ir
        .segment(STEP_ID)
        .map(|s| match &s.payload {
            lumen_ir::Payload::Step { title, .. } => title.clone(),
            _ => panic!("step payload"),
        })
        .unwrap();
    assert_eq!(renamed, "Renamed");

    // 5. One undo — in the session that accepted, as the App does — restores
    // the exact previous project state and persists.
    session.undo().expect("undo");
    let mut store = DirProjectStore::open(&root);
    store.save(session.ir()).expect("persist undo");
    let store = DirProjectStore::open(&root);
    let pkg = ProjectPackage::open_and_verify(&store).expect("reopen after undo");
    assert_eq!(
        pkg.project.ir.project_fingerprint(),
        fp_before,
        "one undo restores the pre-accept project byte-for-byte semantics"
    );
}

// ---------------------------------------------------------------- immediate policy

#[test]
fn immediate_policy_applies_safe_text_edits_and_rejects_timeline_commands() {
    let tmp = tempfile::tempdir().unwrap();
    let (proj, fp, ctx) = fixture(tmp.path());

    // Wrong expected_text → CAS refusal with both sides reported.
    let stale_text = serde_json::json!({
        "policy": "immediate",
        "expected_project": fp,
        "expected_context": ctx,
        "summary": "fix typo",
        "commands": [{
            "kind": "set_subtitle_text",
            "cue_id": SUBTITLE_ID,
            "expected_text": "旧的文本",
            "new_text": SUBTITLE_FIXED_TEXT
        }]
    })
    .to_string();
    let plan = tmp.path().join("stale-text.json");
    std::fs::write(&plan, stale_text).unwrap();
    let (code, json) = run_lumen(&["plan", "submit", &proj, plan.to_str().unwrap()]);
    assert_eq!(code, 1);
    assert_eq!(error_code(&json), "STALE_TEXT");
    assert_eq!(
        json["error"]["actual"], SUBTITLE_TEXT,
        "the latest text is reported back"
    );

    // Correct expected_text → lands immediately and persists.
    let good = serde_json::json!({
        "policy": "immediate",
        "expected_project": fp,
        "expected_context": ctx,
        "summary": "fix typo",
        "commands": [{
            "kind": "set_subtitle_text",
            "cue_id": SUBTITLE_ID,
            "expected_text": SUBTITLE_TEXT,
            "new_text": SUBTITLE_FIXED_TEXT
        }]
    })
    .to_string();
    let plan = tmp.path().join("good.json");
    std::fs::write(&plan, good).unwrap();
    let (code, json) = run_lumen(&["plan", "submit", &proj, plan.to_str().unwrap()]);
    assert_eq!(code, 0, "{json}");
    assert_eq!(json["data"]["status"], "applied");
    assert_eq!(json["data"]["auto_applied"], true);
    assert_eq!(json["data"]["undo_depth"], 1);
    let root_path = std::path::Path::new(&proj);
    assert!(!root_path.join("proposal/pending.json").exists());
    let ir_bytes = std::fs::read(root_path.join("project.json")).unwrap();
    let text = String::from_utf8_lossy(&ir_bytes);
    assert!(text.contains(SUBTITLE_FIXED_TEXT), "the edit is persisted");

    // Timeline-touching commands can never be Immediate.
    let bad_policy = serde_json::json!({
        "policy": "immediate",
        "expected_project": json["data"]["project_fingerprint"].as_str().unwrap(),
        "expected_context": ctx,
        "summary": "ripple delete",
        "commands": [{ "kind": "ripple_delete_range", "timeline_range": [100_000, 200_000] }]
    })
    .to_string();
    let plan = tmp.path().join("bad-policy.json");
    std::fs::write(&plan, bad_policy).unwrap();
    let (code, json) = run_lumen(&["plan", "submit", &proj, plan.to_str().unwrap()]);
    assert_eq!(code, 1);
    assert_eq!(error_code(&json), "IMMEDIATE_NOT_ALLOWED");
}

// ---------------------------------------------------------------- error paths

#[test]
fn missing_package_and_bad_usage_report_structured_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let ghost = tmp.path().join("ghost.lumenproj");

    let (code, json) = run_lumen(&["context", ghost.to_str().unwrap()]);
    assert_eq!(code, 1);
    assert_eq!(error_code(&json), "PACKAGE_NOT_FOUND");

    let (code, json) = run_lumen(&["frobnicate"]);
    assert_eq!(code, 1);
    assert_eq!(error_code(&json), "USAGE");

    let (code, json) = run_lumen(&[]);
    assert_eq!(code, 1);
    assert_eq!(error_code(&json), "USAGE");
}
