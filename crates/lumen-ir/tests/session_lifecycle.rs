//! `EditorSession` lifecycle (architecture §5.3 / decision I6): Immediate applies and
//! undoes in one step; Immediate refuses timeline/picture commands; Proposal is staged
//! until accepted. Fixtures: `fixtures/project-v2.json`; expected values are literals.

mod common;

use common::*;
use lumen_ir::{Command, CommitStatus, IrError};

#[test]
fn immediate_text_edit_applies_and_undoes_in_one_step() {
    let mut s = session();
    let before = s.ir().clone();
    let receipt = s
        .commit(immediate(rename_step("p1", "点击「设置」")))
        .unwrap();
    assert_eq!(receipt.status, CommitStatus::Applied);
    assert_eq!(step_title(s.ir(), "p1"), "点击「设置」");
    assert_ne!(s.project_fingerprint(), before.project_fingerprint());

    s.undo().unwrap();
    assert_eq!(s.ir(), &before, "undo must restore the exact prior IR");

    s.redo().unwrap();
    assert_eq!(step_title(s.ir(), "p1"), "点击「设置」");

    // Nothing left to redo after a fresh edit: a new commit clears the redo stack.
    s.undo().unwrap();
    s.commit(immediate(rename_step("p1", "另一标题"))).unwrap();
    assert_eq!(s.redo(), Err(IrError::NothingToRedo));
}

#[test]
fn immediate_policy_rejects_timeline_or_picture_commands_without_a_trace() {
    let mut s = session();
    let before = s.ir().clone();

    let split = immediate(split_at(5_000_000));
    assert_eq!(
        s.validate(&split).error,
        Some(IrError::ImmediateNotAllowed {
            command: "split_main_at"
        })
    );
    assert_eq!(
        s.commit(split).unwrap_err(),
        IrError::ImmediateNotAllowed {
            command: "split_main_at"
        }
    );
    assert_eq!(
        s.ir(),
        &before,
        "a rejected transaction must not touch the IR"
    );
    assert_eq!(
        s.undo(),
        Err(IrError::NothingToUndo),
        "and must not push an undo step"
    );

    let del = immediate(Command::DeleteSegment {
        segment_id: "s1".into(),
    });
    assert_eq!(
        s.commit(del).unwrap_err(),
        IrError::ImmediateNotAllowed {
            command: "delete_segment"
        }
    );
    assert_eq!(s.ir(), &before);
}

#[test]
fn mixed_immediate_batch_is_rejected_as_a_whole() {
    let mut s = session();
    let before = s.ir().clone();
    let mut tx = immediate(rename_step("p1", "会成功的那一半"));
    tx.commands.push(split_at(5_000_000));
    let err = s.commit(tx).unwrap_err();
    assert_eq!(
        err,
        IrError::ImmediateNotAllowed {
            command: "split_main_at"
        }
    );
    // Atomic: the safe half must not have landed either.
    assert_eq!(s.ir(), &before);
}

#[test]
fn proposal_is_staged_until_accepted_then_undoes_in_one_step() {
    let mut s = session();
    let before = s.ir().clone();
    let receipt = s
        .commit(proposal(vec![
            split_at(5_000_000),
            Command::DeleteSegment {
                segment_id: "z1".into(),
            },
        ]))
        .unwrap();
    assert_eq!(receipt.status, CommitStatus::Staged);
    assert_eq!(s.ir(), &before, "staging must not touch the IR");
    assert_eq!(s.undo_depth(), 0, "staging must not create an undo step");
    assert!(s.pending_proposal().is_some());

    // Only one proposal may be pending at a time.
    assert_eq!(
        s.commit(proposal(vec![Command::DeleteSegment {
            segment_id: "u1".into()
        }]))
        .unwrap_err(),
        IrError::ProposalPending
    );

    let accepted = s.accept_proposal().unwrap();
    assert_eq!(accepted.status, CommitStatus::Applied);
    assert!(s.pending_proposal().is_none());
    assert_eq!(track_count(s.ir(), "t_main"), 2, "s1 split at 5s into two");
    assert_eq!(track_count(s.ir(), "t_zoom"), 0, "z1 deleted");

    // Accepting a proposal is exactly one undo step for all of its commands.
    s.undo().unwrap();
    assert_eq!(s.ir(), &before);
    s.redo().unwrap();
    assert_eq!(track_count(s.ir(), "t_main"), 2);
    assert_eq!(track_count(s.ir(), "t_zoom"), 0);
}

#[test]
fn rejecting_a_proposal_discards_it_without_a_trace() {
    let mut s = session();
    let before = s.ir().clone();
    s.commit(proposal(vec![split_at(5_000_000)])).unwrap();
    s.reject_proposal().unwrap();
    assert_eq!(s.ir(), &before);
    assert_eq!(s.undo_depth(), 0);
    assert!(s.pending_proposal().is_none());
    assert_eq!(s.accept_proposal().unwrap_err(), IrError::NoProposal);
    assert_eq!(s.reject_proposal().unwrap_err(), IrError::NoProposal);
}
