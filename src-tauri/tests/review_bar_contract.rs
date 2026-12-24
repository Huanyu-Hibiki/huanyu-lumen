//! Review-bar contract (M2-4 slice 1): the App-side half of the staged
//! proposal handoff. The CLI side (`lumen plan submit` → `proposal/pending.json`)
//! is black-box tested in `crates/lumen-cli`; here the package receives a
//! staged proposal exactly as the CLI would write it, and the `TimelineSession`
//! review-bar entry points must stage → accept (one undo step, persisted) or
//! reject (IR untouched), with stale guards refused and never cleared.

use std::fs;
use std::path::{Path, PathBuf};

use huanyu_lumen_lib::timeline_session::TimelineSession;
use lumen_ir::{
    ApplyPolicy, Command, DirProjectStore, PendingProposal, ProjectPackage, ProjectStore,
    Transaction,
};

fn sample_root() -> PathBuf {
    concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../.scratch/samples/lumen-sample.lumenproj"
    )
    .into()
}

/// Copies the sample package so tests never mutate the shared fixture on disk.
fn sample_copy(tag: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join(tag);
    copy_dir(&sample_root(), &root);
    (dir, root)
}

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).expect("create dst");
    for entry in fs::read_dir(src).expect("read src") {
        let entry = entry.expect("entry");
        let ty = entry.file_type().expect("file type");
        let target = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).expect("copy file");
        }
    }
}

fn fingerprints(root: &Path) -> (lumen_ir::Fingerprint, lumen_ir::Fingerprint) {
    let store = DirProjectStore::open(root);
    let pkg = ProjectPackage::open_and_verify(&store).expect("open sample copy");
    (
        pkg.project.ir.project_fingerprint(),
        pkg.project.context_fingerprint(),
    )
}

/// Simulates `lumen plan submit` by staging a proposal file exactly like the
/// CLI does (the CLI itself is exercised end-to-end in `crates/lumen-cli`).
fn stage_like_cli(
    root: &Path,
    project_fp: &lumen_ir::Fingerprint,
    context_fp: &lumen_ir::Fingerprint,
    new_title: &str,
) -> PendingProposal {
    let tx = Transaction {
        policy: ApplyPolicy::Proposal,
        expected_project: Some(project_fp.clone()),
        expected_context: Some(context_fp.clone()),
        summary: format!("rename {new_title}"),
        commands: vec![Command::SetStepTitle {
            step_id: "p1".into(),
            new_title: new_title.into(),
        }],
    };
    let proposal = PendingProposal::new(
        tx,
        "0.1.0-test".into(),
        1_764_000_000_000,
        project_fp.as_str(),
    );
    let mut store = DirProjectStore::open(root);
    store
        .write_pending_proposal(&proposal)
        .expect("stage like CLI");
    proposal
}

#[test]
fn staged_proposal_is_listed_then_accepts_as_one_undo_step_and_persists() {
    let (_dir, root) = sample_copy("review-accept");
    let (fp_before, ctx_fp) = fingerprints(&root);
    let proposal = stage_like_cli(&root, &fp_before, &ctx_fp, "Renamed by agent");

    let mut session = TimelineSession::open_package_persisting(&root).expect("open");

    // Not staged yet: the summary comes from the file, staging is explicit.
    let listed = session.pending_summary().expect("summary before staging");
    assert_eq!(
        listed.as_ref().map(|s| s.proposal_id.as_str()),
        Some(proposal.proposal_id.as_str())
    );

    assert!(session.stage_pending_from_store().expect("stage"));
    let listed = session
        .pending_summary()
        .expect("summary after staging")
        .expect("some");
    assert_eq!(listed.summary, "rename Renamed by agent");
    assert_eq!(listed.command_count, 1);
    // Idempotent: a second poll must not double-stage.
    assert!(!session.stage_pending_from_store().expect("stage again"));

    let (receipt, state) = session.accept_pending().expect("accept");
    assert_eq!(receipt.undo_depth, 1, "the accept is exactly one undo step");
    let step = state
        .tracks
        .iter()
        .find(|t| t.kind == "step")
        .expect("step track")
        .segments
        .iter()
        .find(|s| s.id == "p1")
        .expect("p1");
    assert_eq!(step.label, "Renamed by agent");

    // The landing is durable: reopen shows the new title and no staging file.
    let reopened = TimelineSession::open_package(&root).expect("reopen");
    let store = DirProjectStore::open(&root);
    assert!(store.read_pending_proposal().expect("read").is_none());
    let (fp_after, _) = fingerprints(&root);
    assert_ne!(
        fp_before, fp_after,
        "the accepted proposal moved the project fingerprint"
    );
    let st = reopened.state();
    let step = st
        .tracks
        .iter()
        .find(|t| t.kind == "step")
        .expect("step track")
        .segments
        .iter()
        .find(|s| s.id == "p1")
        .expect("p1");
    assert_eq!(step.label, "Renamed by agent");
}

#[test]
fn stale_guards_refuse_the_accept_and_keep_the_staging_file() {
    let (_dir, root) = sample_copy("review-stale");
    let (fp_before, ctx_fp) = fingerprints(&root);
    let proposal = stage_like_cli(&root, &fp_before, &ctx_fp, "Stale rename");
    let mut session = TimelineSession::open_package(&root).expect("open");
    assert!(session.stage_pending_from_store().expect("stage"));

    // A GUI edit lands after the proposal was submitted: the staged proposal
    // is now outdated (decision I4) and must refuse, never merge silently.
    session.set_step_title("p2", "GUI edit").expect("gui edit");

    let err = session
        .accept_pending()
        .expect_err("stale accept must refuse");
    assert!(
        err.to_string().contains("stale project fingerprint"),
        "the refusal must name the stale guard: {err}"
    );
    // The proposal stays staged so the user can decide (reject / resubmit).
    let store = DirProjectStore::open(&root);
    let still = store
        .read_pending_proposal()
        .expect("read")
        .expect("still staged");
    assert_eq!(still.proposal_id, proposal.proposal_id);
    // GUI edits stay in memory until a landing persists them, so the file on
    // disk is unchanged and still matches the staged guard's expectation base.
    assert_eq!(fingerprints(&root).0, fp_before);
}

#[test]
fn reject_drops_the_staging_file_and_leaves_the_ir_untouched() {
    let (_dir, root) = sample_copy("review-reject");
    let (fp_before, ctx_fp) = fingerprints(&root);
    stage_like_cli(&root, &fp_before, &ctx_fp, "Never applied");

    let mut session = TimelineSession::open_package_persisting(&root).expect("open");
    assert!(session.stage_pending_from_store().expect("stage"));
    let state = session.reject_pending().expect("reject");

    let store = DirProjectStore::open(&root);
    assert!(store.read_pending_proposal().expect("read").is_none());
    assert_eq!(
        fingerprints(&root).0,
        fp_before,
        "a rejected proposal must not move the project fingerprint"
    );
    let step = state
        .tracks
        .iter()
        .find(|t| t.kind == "step")
        .expect("step track")
        .segments
        .iter()
        .find(|s| s.id == "p1")
        .expect("p1");
    assert_eq!(step.label, "Start");
}

#[test]
fn a_proposal_file_removed_outside_the_session_cannot_land() {
    let (_dir, root) = sample_copy("review-ghost");
    let (fp_before, ctx_fp) = fingerprints(&root);
    stage_like_cli(&root, &fp_before, &ctx_fp, "Ghost rename");
    let mut session = TimelineSession::open_package(&root).expect("open");
    assert!(session.stage_pending_from_store().expect("stage"));

    // The staging file vanishes (external cleanup) before the user decides.
    let mut store = DirProjectStore::open(&root);
    store.delete_pending_proposal().expect("external delete");

    // Self-healing: the next poll drops the ghost, and accept has nothing to land.
    let _ = session.stage_pending_from_store().expect("poll");
    let err = session
        .accept_pending()
        .expect_err("no proposal must remain");
    assert!(
        err.to_string().contains("no proposal"),
        "unexpected error: {err}"
    );
    assert_eq!(fingerprints(&root).0, fp_before, "nothing was landed");
}
