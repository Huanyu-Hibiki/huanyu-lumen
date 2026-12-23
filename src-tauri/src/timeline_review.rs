//! Review-bar staging/accept/reject methods split from
//! [`crate::timeline_session`] to keep every source file under 400 lines.

use lumen_ir::{ApplyPolicy, CommitReceipt, DirProjectStore, ProjectStore};
use serde::Serialize;

use crate::timeline_session::{TimelineSession, TimelineSessionError, TimelineState};

/// Review-bar summary of the proposal staged by a headless `lumen plan submit`
/// (M2-4). The package's `proposal/pending.json` file is the source of truth.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PendingSummary {
    pub proposal_id: String,
    pub summary: String,
    pub command_count: usize,
    pub staged_at_unix_ms: i64,
}

impl TimelineSession {
    /// Stages the package's pending proposal (M2-4 review-bar handoff) into
    /// this session. Idempotent and self-healing: a proposal whose staging file
    /// disappeared is dropped from the session so no ghost proposal can land.
    pub fn stage_pending_from_store(&mut self) -> Result<bool, TimelineSessionError> {
        let store = DirProjectStore::open(&self.root);
        let stored = store
            .read_pending_proposal()
            .map_err(|e| TimelineSessionError::Package(e.to_string()))?;
        match stored {
            None => {
                if self.session.pending_proposal().is_some() {
                    self.session
                        .reject_proposal()
                        .map_err(|e| TimelineSessionError::Rejected(e.to_string()))?;
                }
                Ok(false)
            }
            Some(proposal) => {
                if self.session.pending_proposal().is_some() {
                    return Ok(false);
                }
                if proposal.transaction.policy != ApplyPolicy::Proposal {
                    return Err(TimelineSessionError::Package(format!(
                        "staged proposal {} is not a Proposal transaction",
                        proposal.proposal_id
                    )));
                }
                self.session
                    .commit(proposal.transaction)
                    .map_err(|e| TimelineSessionError::Rejected(e.to_string()))?;
                Ok(true)
            }
        }
    }

    /// Review-bar summary of the currently staged proposal, or `None`.
    pub fn pending_summary(&self) -> Result<Option<PendingSummary>, TimelineSessionError> {
        let store = DirProjectStore::open(&self.root);
        let stored = store
            .read_pending_proposal()
            .map_err(|e| TimelineSessionError::Package(e.to_string()))?;
        Ok(stored.map(|p| PendingSummary {
            proposal_id: p.proposal_id,
            summary: p.transaction.summary,
            command_count: p.transaction.commands.len(),
            staged_at_unix_ms: p.staged_at_unix_ms,
        }))
    }

    /// Accepts the pending proposal as one undo step, persists the IR, and
    /// clears the staging file strictly after persistence succeeds.
    pub fn accept_pending(
        &mut self,
    ) -> Result<(CommitReceipt, TimelineState), TimelineSessionError> {
        self.stage_pending_from_store()?;
        let receipt = self
            .session
            .accept_proposal()
            .map_err(|e| TimelineSessionError::Rejected(e.to_string()))?;
        let ir = self.session.ir().clone();
        let mut store = DirProjectStore::open(&self.root);
        store
            .save(&ir)
            .map_err(|e| TimelineSessionError::Package(e.to_string()))?;
        store
            .delete_pending_proposal()
            .map_err(|e| TimelineSessionError::Package(e.to_string()))?;
        Ok((receipt, self.state()))
    }

    /// Rejects the pending proposal: drops the staged transaction and removes
    /// the staging file. The IR is untouched.
    pub fn reject_pending(&mut self) -> Result<TimelineState, TimelineSessionError> {
        let mut store = DirProjectStore::open(&self.root);
        let file_pending = store
            .read_pending_proposal()
            .map_err(|e| TimelineSessionError::Package(e.to_string()))?;
        if file_pending.is_some() {
            self.stage_pending_from_store()?;
            self.session
                .reject_proposal()
                .map_err(|e| TimelineSessionError::Rejected(e.to_string()))?;
            store
                .delete_pending_proposal()
                .map_err(|e| TimelineSessionError::Package(e.to_string()))?;
        } else if self.session.pending_proposal().is_some() {
            self.session
                .reject_proposal()
                .map_err(|e| TimelineSessionError::Rejected(e.to_string()))?;
        }
        Ok(self.state())
    }
}
