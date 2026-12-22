//! Pending-proposal persistence (M2-4 slice 1): the handoff file between a
//! headless `lumen` CLI submit and the App review bar. The proposal must
//! survive the CLI process exit, so it is staged *inside the package* at
//! `proposal/pending.json` and cleared when the App lands or rejects it.

use lumen_ir::{
    ApplyPolicy, Command, DirProjectStore, MemProjectStore, PendingProposal, ProjectStore, TimeUs,
    Transaction,
};

fn tx() -> Transaction {
    Transaction {
        policy: ApplyPolicy::Proposal,
        expected_project: None,
        expected_context: None,
        summary: "rename step p1".into(),
        commands: vec![Command::SetStepTitle {
            step_id: "p1".into(),
            new_title: "Renamed".into(),
        }],
    }
}

fn proposal(now_ms: i64) -> PendingProposal {
    PendingProposal::new(
        tx(),
        "0.1.0-test".into(),
        now_ms,
        "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    )
}

#[test]
fn pending_proposal_round_trips_through_mem_store_and_deletes_idempotently() {
    let mut store = MemProjectStore::new();
    assert!(
        store.read_pending_proposal().expect("empty read").is_none(),
        "a fresh package has no pending proposal"
    );

    let p = proposal(1_764_000_000_000);
    store.write_pending_proposal(&p).expect("stage");
    assert_eq!(
        store.read_pending_proposal().expect("re-read").as_ref(),
        Some(&p),
        "the staged proposal survives process exit verbatim"
    );

    store.delete_pending_proposal().expect("clear");
    assert!(
        store
            .read_pending_proposal()
            .expect("post-delete")
            .is_none()
    );
    store
        .delete_pending_proposal()
        .expect("delete is idempotent");
}

#[test]
fn pending_proposal_round_trips_through_dir_store() {
    let root = tempfile::tempdir().expect("tempdir");
    let mut store = DirProjectStore::open(root.path());

    store
        .read_pending_proposal()
        .expect("no pending proposal file yet");
    let p = proposal(1_764_000_000_001);
    store.write_pending_proposal(&p).expect("stage");

    let reopened = DirProjectStore::open(root.path());
    assert_eq!(
        reopened.read_pending_proposal().expect("reopen").as_ref(),
        Some(&p),
        "a new process (the App) sees exactly what the CLI staged"
    );

    let mut reopened = reopened;
    reopened.delete_pending_proposal().expect("clear");
    assert!(
        reopened
            .read_pending_proposal()
            .expect("post-delete")
            .is_none()
    );
}

#[test]
fn proposal_ids_are_deterministic_inputs_and_unique_across_inputs() {
    let fp = "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let a = PendingProposal::new(tx(), "0.1.0".into(), 5_000, fp);
    let b = PendingProposal::new(tx(), "0.1.0".into(), 5_000, fp);
    let c = PendingProposal::new(tx(), "0.1.0".into(), 6_000, fp);
    assert_eq!(a.proposal_id, b.proposal_id, "same inputs, same id");
    assert_ne!(a.proposal_id, c.proposal_id, "new clock tick, new id");
    assert!(a.proposal_id.starts_with("p_"));
    assert_eq!(a.transaction, tx());
    assert_eq!(a.staged_at_unix_ms, 5_000);
    assert_eq!(a.cli_version, "0.1.0");
    assert_eq!(a.schema_version, 1);
    // The transaction must keep its round-trip shape through JSON (I4 guards live in it).
    let bytes = serde_json::to_vec(&a).expect("serialize");
    let back: PendingProposal = serde_json::from_slice(&bytes).expect("deserialize");
    assert_eq!(back, a);
}

#[test]
fn transaction_time_fields_stay_i64_microseconds_through_a_staged_proposal() {
    let mut t = tx();
    t.commands = vec![Command::RippleDeleteRange {
        timeline_range: [TimeUs(3_600_000), TimeUs(9_200_000)],
    }];
    let p = PendingProposal::new(t, "0.1.0".into(), 1, "sha256:aa");
    let bytes = serde_json::to_vec_pretty(&p).expect("serialize");
    let text = String::from_utf8(bytes).expect("utf8");
    assert!(
        text.contains("3600000"),
        "time fields must stay raw i64 microseconds, never seconds"
    );
}
