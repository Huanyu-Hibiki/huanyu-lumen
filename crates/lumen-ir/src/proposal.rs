//! Pending proposal staging (M2-4): the handoff file between a headless
//! `lumen` CLI submit and the App review bar.
//!
//! A submitted [`Transaction`] with `policy: proposal` is validated against
//! the current session state, then staged *inside the package* at
//! `proposal/pending.json` (one atomic replace). The App reads it when the
//! project opens (or on poll), shows it in the review bar, and — on accept —
//! lands it through `EditorSession::accept_proposal` as exactly one undo
//! step, persists the IR and clears the file. On reject the file is simply
//! removed. The staged transaction carries its own double-fingerprint CAS
//! guards, so a project that changed between staging and acceptance is
//! refused, never silently merged (decision I4).

use serde::{Deserialize, Serialize};

use crate::command::Transaction;

/// Package-relative location of the staged proposal.
pub const PENDING_PROPOSAL_PATH: &str = "proposal/pending.json";

/// Schema version of [`PendingProposal`]; readers refuse newer schemas.
pub const PENDING_PROPOSAL_SCHEMA_VERSION: u32 = 1;

/// One staged, not-yet-accepted proposal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PendingProposal {
    pub schema_version: u32,
    /// Stable handle for receipts and logs; derived from the clock tick and
    /// the project fingerprint prefix, so resubmitting the same plan at the
    /// same instant on the same project is detectable, never random.
    pub proposal_id: String,
    pub staged_at_unix_ms: i64,
    /// Version of the CLI that staged this proposal.
    pub cli_version: String,
    /// The guarded transaction to land on acceptance.
    pub transaction: Transaction,
}

impl PendingProposal {
    pub fn new(
        transaction: Transaction,
        cli_version: String,
        staged_at_unix_ms: i64,
        project_fingerprint: &str,
    ) -> Self {
        let hex = project_fingerprint
            .strip_prefix("sha256:")
            .unwrap_or(project_fingerprint);
        let short = &hex[..hex.len().min(8)];
        PendingProposal {
            schema_version: PENDING_PROPOSAL_SCHEMA_VERSION,
            proposal_id: format!("p_{staged_at_unix_ms}_{short}"),
            staged_at_unix_ms,
            cli_version,
            transaction,
        }
    }
}
