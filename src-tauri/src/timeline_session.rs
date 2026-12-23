//! Timeline session service (M1-3 slice 3): owns the `EditorSession` for
//! the shell's timeline UI. Tauri commands call into it; the gesture→
//! command translation and the magnet math stay in [`crate::timeline`].

use std::path::{Path, PathBuf};

use lumen_ir::{
    ApplyPolicy, Command, CommitReceipt, DirProjectStore, EditorSession, ProjectPackage,
    ProjectStore, TimeUs, Transaction, project_source_to_timeline,
};
use serde::Serialize;
use thiserror::Error;

pub use crate::timeline_view::{SegmentView, TimelineState, TrackView};

#[derive(Debug, Error)]
pub enum TimelineSessionError {
    #[error("timeline session feature not implemented yet: {0}")]
    NotImplemented(&'static str),
    #[error("package: {0}")]
    Package(String),
    #[error("edit rejected: {0}")]
    Rejected(String),
}

/// Review-bar summary of the proposal staged by a headless `lumen plan submit`
/// (M2-4). The package's `proposal/pending.json` file is the source of truth.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PendingSummary {
    pub proposal_id: String,
    pub summary: String,
    pub command_count: usize,
    pub staged_at_unix_ms: i64,
}

pub struct TimelineSession {
    pub(crate) session: EditorSession,
    /// The `.lumenproj` root this session was opened from; proposal staging and
    /// persistence round-trip through it.
    root: PathBuf,
}

impl TimelineSession {
    pub(crate) fn session_ir(&self) -> &lumen_ir::ProjectIr {
        self.session.ir()
    }

    pub fn ir_snapshot(&self) -> lumen_ir::ProjectIr {
        self.session.ir().clone()
    }

    /// Projects a material source instant onto the timeline (test seam).
    pub fn project_source_to_timeline(&self, material_id: &str, source_us: i64) -> Option<i64> {
        project_source_to_timeline(self.session.ir(), material_id, TimeUs(source_us)).map(|t| t.0)
    }

    /// Opens and verifies the `.lumenproj` directory at `root` through the
    /// M0-3 [`ProjectPackage::open_and_verify`] gate and seeds `context_fingerprint`.
    pub fn open_package(root: &Path) -> Result<Self, TimelineSessionError> {
        let store = DirProjectStore::open(root);
        let pkg = ProjectPackage::open_and_verify(&store)
            .map_err(|e| TimelineSessionError::Package(e.to_string()))?;
        let ctx_fp = pkg.project.context_fingerprint();
        let mut session = EditorSession::new(pkg.project.ir);
        session.set_context_fingerprint(Some(ctx_fp));
        Ok(Self {
            session,
            root: root.to_path_buf(),
        })
    }

    /// The `.lumenproj` root this session edits.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Stages the package's pending proposal (M2-4 review-bar handoff) into
    /// this session. Idempotent and self-healing: a proposal whose staging file
    /// disappeared is dropped from the session so no ghost proposal can land.
    /// Returns whether it staged now.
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
    /// Review-bar summary of the currently staged proposal, or `None`. The
    /// staging file, not the in-memory session, is authoritative.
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

    /// Accepts the pending proposal as exactly one undo step, persists the IR
    /// to the package and clears the staging file. The staging file is only
    /// cleared after the IR is durably saved, so a crash in between re-stages
    /// the same proposal instead of losing the acceptance.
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

    /// Current state snapshot for the frontend.
    pub fn state(&self) -> TimelineState {
        crate::timeline_view::build_state(&self.session)
    }

    pub(crate) fn commit(&mut self, command: Command) -> Result<(), TimelineSessionError> {
        self.session
            .commit(Transaction {
                policy: ApplyPolicy::Proposal,
                expected_project: None,
                expected_context: None,
                summary: command.name().into(),
                commands: vec![command],
            })
            .map_err(|e| TimelineSessionError::Rejected(e.to_string()))?;
        self.session
            .accept_proposal()
            .map_err(|e| TimelineSessionError::Rejected(e.to_string()))?;
        Ok(())
    }

    pub fn split(&mut self, t_us: i64) -> Result<TimelineState, TimelineSessionError> {
        self.commit(Command::SplitMainAt {
            timeline_us: TimeUs(t_us),
        })?;
        Ok(self.state())
    }

    pub fn delete(&mut self, segment_id: &str) -> Result<TimelineState, TimelineSessionError> {
        self.commit(Command::DeleteSegment {
            segment_id: segment_id.into(),
        })?;
        Ok(self.state())
    }

    pub fn move_segment(
        &mut self,
        segment_id: &str,
        to_index: usize,
    ) -> Result<TimelineState, TimelineSessionError> {
        self.commit(Command::MoveSegment {
            segment_id: segment_id.into(),
            to_index,
        })?;
        Ok(self.state())
    }

    pub fn set_speed(
        &mut self,
        segment_id: &str,
        speed: f64,
    ) -> Result<TimelineState, TimelineSessionError> {
        self.commit(Command::SetSpeed {
            segment_id: segment_id.into(),
            speed,
        })?;
        Ok(self.state())
    }

    /// Drag-reorder handler for `MainVideo` segments only: validates membership,
    /// applies 8 px magnet snapping in Rust, and skips no-op moves.
    pub fn move_at_px(
        &mut self,
        segment_id: &str,
        drop_px: f64,
        px_per_second: f64,
        scroll_us: i64,
    ) -> Result<TimelineState, TimelineSessionError> {
        use crate::timeline::TimelineView;
        let view = TimelineView {
            px_per_second,
            scroll_us,
        };
        let ir = self.session_ir();
        let main = ir.track(lumen_ir::TrackKind::MainVideo).ok_or_else(|| {
            TimelineSessionError::Rejected(format!("unknown segment {segment_id}"))
        })?;
        let current_pos = main
            .segments
            .iter()
            .position(|s| s.id == segment_id)
            .ok_or_else(|| {
                TimelineSessionError::Rejected(format!(
                    "only main_video segments can be reordered ({segment_id})"
                ))
            })?;

        let mut boundaries: Vec<i64> = Vec::new();
        let mut cursor = 0_i64;
        for seg in &main.segments {
            if seg.id == segment_id {
                continue;
            }
            let lumen_ir::SegmentAnchor::Media { source, speed, .. } = &seg.anchor else {
                continue;
            };
            let w = ((source[1].0 - source[0].0) as f64 / speed).round() as i64;
            boundaries.push(cursor);
            boundaries.push(cursor + w);
            cursor += w;
        }

        let t_drop = view.time_at_px(drop_px);
        let snapped = view.snap_us(t_drop, &boundaries);

        let mut index = 0_usize;
        let mut cursor = 0_i64;
        for seg in &main.segments {
            if seg.id == segment_id {
                continue;
            }
            let lumen_ir::SegmentAnchor::Media { source, speed, .. } = &seg.anchor else {
                continue;
            };
            let w = ((source[1].0 - source[0].0) as f64 / speed).round() as i64;
            if cursor + w <= snapped {
                index += 1;
            }
            cursor += w;
        }
        if index == current_pos {
            return Ok(self.state());
        }
        self.move_segment(segment_id, index)
    }

    pub fn add_manual_zoom(
        &mut self,
        source_start_us: i64,
        source_end_us: i64,
        rect: [f32; 4],
    ) -> Result<TimelineState, TimelineSessionError> {
        let ir = self.session_ir();
        let mat_id = ir
            .materials
            .iter()
            .find(|(_, m)| m.kind == lumen_ir::MaterialKind::ScreenVideo)
            .map(|(id, _)| id.clone())
            .unwrap_or_else(|| "m_screen".into());
        let mut n = 1_usize;
        let id = loop {
            let candidate = format!("z_manual_{n}");
            if ir.segment(&candidate).is_none() {
                break candidate;
            }
            n += 1;
        };
        let segment = lumen_ir::manual_zoom_from_rect(
            id,
            mat_id,
            [TimeUs(source_start_us), TimeUs(source_end_us)],
            lumen_ir::NormRect {
                x: rect[0],
                y: rect[1],
                w: rect[2],
                h: rect[3],
            },
        );
        self.commit(Command::UpsertZoom { segment })?;
        Ok(self.state())
    }

    pub fn set_camera_layout(
        &mut self,
        layout: &str,
    ) -> Result<TimelineState, TimelineSessionError> {
        let segment_id = self
            .session_ir()
            .track(lumen_ir::TrackKind::Camera)
            .and_then(|t| t.segments.first())
            .map(|s| s.id.clone())
            .ok_or_else(|| TimelineSessionError::Rejected("no camera track segment".into()))?;
        self.commit(Command::SetCameraLayout {
            segment_id,
            layout: layout.into(),
        })?;
        Ok(self.state())
    }

    /// Current `context_fingerprint` seeded by package open or transcript persistence.
    pub fn context_fingerprint(&self) -> Option<lumen_ir::Fingerprint> {
        self.session.context_fingerprint().cloned()
    }

    /// Updates `context_fingerprint` after background semantic enrichment (e.g. idle OCR).
    pub fn set_context_fingerprint(&mut self, fp: lumen_ir::Fingerprint) {
        self.session.set_context_fingerprint(Some(fp));
    }

    /// Replaces the subtitle track as a single undo step and refreshes `context_fingerprint`.
    pub fn apply_transcript(
        &mut self,
        engine: String,
        model: String,
        segments: Vec<lumen_ir::Segment>,
        new_context_fp: Option<lumen_ir::Fingerprint>,
    ) -> Result<TimelineState, TimelineSessionError> {
        self.commit(Command::ReplaceSubtitles {
            engine,
            model,
            segments,
        })?;
        if let Some(fp) = new_context_fp {
            self.session.set_context_fingerprint(Some(fp));
        }
        Ok(self.state())
    }

    pub fn undo(&mut self) -> Result<TimelineState, TimelineSessionError> {
        self.session
            .undo()
            .map_err(|e| TimelineSessionError::Rejected(e.to_string()))?;
        Ok(self.state())
    }

    pub fn redo(&mut self) -> Result<TimelineState, TimelineSessionError> {
        self.session
            .redo()
            .map_err(|e| TimelineSessionError::Rejected(e.to_string()))?;
        Ok(self.state())
    }
}
