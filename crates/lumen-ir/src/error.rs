use thiserror::Error;

use crate::command::Command;
use crate::fingerprint::Fingerprint;
use crate::time::TimeUs;

/// Every way the transaction core can refuse or fail an operation. Each stale
/// variant carries both sides so callers can report the latest state (decision I4).
#[derive(Debug, Clone, PartialEq, Error)]
pub enum IrError {
    #[error("stale project fingerprint: expected {expected}, actual {actual}")]
    StaleFingerprint {
        expected: Fingerprint,
        actual: Fingerprint,
    },
    #[error("stale context fingerprint: expected {expected}, actual {actual}")]
    StaleContext {
        expected: Fingerprint,
        actual: Fingerprint,
    },
    #[error("context fingerprint unavailable in this session; cannot verify expected {expected}")]
    ContextUnavailable { expected: Fingerprint },
    #[error(
        "`{command}` changes timeline or picture and cannot be applied Immediate; submit it as a Proposal"
    )]
    ImmediateNotAllowed { command: &'static str },
    #[error("stale subtitle text for cue `{cue_id}`: expected {expected:?}, actual {actual:?}")]
    StaleText {
        cue_id: String,
        expected: Option<String>,
        actual: Option<String>,
    },
    #[error("segment `{segment_id}` exists but is not a {expected}")]
    WrongSegmentKind {
        segment_id: String,
        expected: &'static str,
    },
    #[error("invalid speed {speed} for segment `{segment_id}`: must be a positive finite number")]
    InvalidSpeed { segment_id: String, speed: f64 },
    #[error("invalid camera layout `{layout}` for segment `{segment_id}`")]
    InvalidCameraLayout { segment_id: String, layout: String },
    #[error("invalid canvas aspect `{aspect}`: expected one of 16:9, 9:16, 1:1")]
    InvalidCanvasAspect { aspect: String },
    #[error("move index {to_index} out of range for the track of segment `{segment_id}`")]
    InvalidMoveIndex { segment_id: String, to_index: usize },
    #[error("unknown segment `{segment_id}`")]
    UnknownSegment { segment_id: String },
    #[error("invalid split point {timeline_us}: not strictly inside a main_video segment")]
    InvalidSplitPoint { timeline_us: TimeUs },
    #[error("invalid zoom cue `{segment_id}`: {reason}")]
    InvalidZoom {
        segment_id: String,
        reason: &'static str,
    },
    #[error("invalid subtitle segment `{segment_id}`: {reason}")]
    InvalidSubtitle {
        segment_id: String,
        reason: &'static str,
    },
    #[error("invalid cut range [{}, {}]: {reason}", range[0], range[1])]
    InvalidCutRange {
        range: [TimeUs; 2],
        reason: &'static str,
    },
    #[error("invalid step segment `{segment_id}`: {reason}")]
    InvalidStep {
        segment_id: String,
        reason: &'static str,
    },
    #[error("invalid annotation segment `{segment_id}`: {reason}")]
    InvalidAnnotation {
        segment_id: String,
        reason: &'static str,
    },
    #[error("nothing to undo")]
    NothingToUndo,
    #[error("nothing to redo")]
    NothingToRedo,
    #[error("a proposal is already pending; accept or reject it first")]
    ProposalPending,
    #[error("no proposal pending")]
    NoProposal,
}

impl IrError {
    pub fn immediate_not_allowed(command: &Command) -> Self {
        IrError::ImmediateNotAllowed {
            command: command.name(),
        }
    }
}
