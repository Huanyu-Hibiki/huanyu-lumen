use crate::command::{ApplyPolicy, Transaction};
use crate::context::{ContextQuery, ProjectContext};
use crate::error::IrError;
use crate::fingerprint::Fingerprint;
use crate::model::ProjectIr;

/// Outcome of [`EditorSession::validate`]: the first error a commit would hit, if any.
#[derive(Debug, Clone, PartialEq)]
pub struct ValidationReport {
    pub error: Option<IrError>,
}

impl ValidationReport {
    pub fn ok(&self) -> bool {
        self.error.is_none()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitStatus {
    /// Landed on the IR and pushed onto the undo stack.
    Applied,
    /// Staged as the pending proposal; the IR is unchanged until accepted.
    Staged,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitReceipt {
    pub status: CommitStatus,
    pub project_fingerprint: Fingerprint,
    pub undo_depth: usize,
}

/// The single transaction core shared by GUI, CLI and (later) MCP (architecture §5.3).
pub struct EditorSession {
    ir: ProjectIr,
    context_fingerprint: Option<Fingerprint>,
    undo_stack: Vec<ProjectIr>,
    redo_stack: Vec<ProjectIr>,
    pending: Option<Transaction>,
}

impl EditorSession {
    pub fn new(ir: ProjectIr) -> Self {
        EditorSession {
            ir,
            context_fingerprint: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            pending: None,
        }
    }

    pub fn ir(&self) -> &ProjectIr {
        &self.ir
    }

    pub fn project_fingerprint(&self) -> Fingerprint {
        self.ir.project_fingerprint()
    }

    pub fn undo_depth(&self) -> usize {
        self.undo_stack.len()
    }

    /// Read-only view for agents and the review bar: derived items projected onto the
    /// timeline, with both fingerprints.
    pub fn query_context(&self, opts: ContextQuery) -> ProjectContext {
        crate::context::build(&self.ir, self.context_fingerprint.clone(), opts)
    }

    pub fn pending_proposal(&self) -> Option<&Transaction> {
        self.pending.as_ref()
    }

    /// The fingerprint of the read-only inputs this session was loaded with, if the host
    /// computed one. Required before any `expected_context` guard can be verified.
    pub fn set_context_fingerprint(&mut self, fingerprint: Option<Fingerprint>) {
        self.context_fingerprint = fingerprint;
    }

    pub fn context_fingerprint(&self) -> Option<&Fingerprint> {
        self.context_fingerprint.as_ref()
    }

    pub fn accept_proposal(&mut self) -> Result<CommitReceipt, IrError> {
        let tx = self.pending.take().ok_or(IrError::NoProposal)?;
        self.check_guards(&tx)?;
        let next = self.applied_clone(&tx)?;
        self.land(next)
    }

    pub fn reject_proposal(&mut self) -> Result<(), IrError> {
        self.pending.take().map(|_| ()).ok_or(IrError::NoProposal)
    }

    /// Dry-run of the exact path a commit takes, on a scratch clone: guards first, then
    /// every command applied in order. Reports the first error a real commit would hit.
    pub fn validate(&self, tx: &Transaction) -> ValidationReport {
        ValidationReport {
            error: self
                .check_guards(tx)
                .and_then(|()| self.applied_clone(tx).map(|_| ()))
                .err(),
        }
    }

    pub fn commit(&mut self, tx: Transaction) -> Result<CommitReceipt, IrError> {
        self.check_guards(&tx)?;
        let next = self.applied_clone(&tx)?;
        if tx.policy == ApplyPolicy::Proposal {
            if self.pending.is_some() {
                return Err(IrError::ProposalPending);
            }
            let receipt = CommitReceipt {
                status: CommitStatus::Staged,
                project_fingerprint: self.project_fingerprint(),
                undo_depth: self.undo_stack.len(),
            };
            self.pending = Some(tx);
            return Ok(receipt);
        }
        self.land(next)
    }

    /// Applies every command onto a clone of the IR. Nothing in the session moves.
    fn applied_clone(&self, tx: &Transaction) -> Result<ProjectIr, IrError> {
        let mut next = self.ir.clone();
        for cmd in &tx.commands {
            crate::command::apply(&mut next, cmd)?;
        }
        Ok(next)
    }

    /// Swaps in an already-applied IR as exactly one undo step.
    fn land(&mut self, next: ProjectIr) -> Result<CommitReceipt, IrError> {
        let prev = std::mem::replace(&mut self.ir, next);
        self.undo_stack.push(prev);
        self.redo_stack.clear();
        Ok(CommitReceipt {
            status: CommitStatus::Applied,
            project_fingerprint: self.project_fingerprint(),
            undo_depth: self.undo_stack.len(),
        })
    }

    /// Refusals that depend only on the transaction and the session state, never on
    /// command application. Checked before anything is touched, at submit time and
    /// again at accept time. Order: fingerprints first (stale state is the root cause),
    /// then policy.
    fn check_guards(&self, tx: &Transaction) -> Result<(), IrError> {
        if let Some(expected) = &tx.expected_project {
            let actual = self.project_fingerprint();
            if expected != &actual {
                return Err(IrError::StaleFingerprint {
                    expected: expected.clone(),
                    actual,
                });
            }
        }
        if let Some(expected) = &tx.expected_context {
            match &self.context_fingerprint {
                None => {
                    return Err(IrError::ContextUnavailable {
                        expected: expected.clone(),
                    });
                }
                Some(actual) if actual != expected => {
                    return Err(IrError::StaleContext {
                        expected: expected.clone(),
                        actual: actual.clone(),
                    });
                }
                _ => {}
            }
        }
        if tx.policy == ApplyPolicy::Immediate {
            if let Some(unsafe_cmd) = tx.commands.iter().find(|c| !c.is_immediate_safe()) {
                return Err(IrError::immediate_not_allowed(unsafe_cmd));
            }
        }
        Ok(())
    }

    pub fn undo(&mut self) -> Result<(), IrError> {
        let prev = self.undo_stack.pop().ok_or(IrError::NothingToUndo)?;
        let current = std::mem::replace(&mut self.ir, prev);
        self.redo_stack.push(current);
        Ok(())
    }

    /// Whether a redo would land anything (UI enable/disable).
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn redo(&mut self) -> Result<(), IrError> {
        let next = self.redo_stack.pop().ok_or(IrError::NothingToRedo)?;
        let current = std::mem::replace(&mut self.ir, next);
        self.undo_stack.push(current);
        Ok(())
    }
}
