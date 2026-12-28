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
                if self.has_pending_proposal() {
                    self.reject_staged_proposal()?;
                }
                Ok(false)
            }
            Some(proposal) => {
                if self.has_pending_proposal() {
                    return Ok(false);
                }
                if proposal.transaction.policy != ApplyPolicy::Proposal {
                    return Err(TimelineSessionError::Package(format!(
                        "staged proposal {} is not a Proposal transaction",
                        proposal.proposal_id
                    )));
                }
                self.stage_proposal_transaction(proposal.transaction)?;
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
        let receipt = self.accept_staged_proposal()?;
        if self.persists_on_commit() {
            self.persist_if_enabled()?;
            let mut store = DirProjectStore::open(&self.root);
            store
                .delete_pending_proposal()
                .map_err(|e| TimelineSessionError::Package(e.to_string()))?;
        }
        Ok((receipt, self.state()))
    }

    /// Rejects the pending proposal: drops the staged transaction and removes
    /// the staging file only for writable sessions (shared read-only samples
    /// stay untouched on disk).
    pub fn reject_pending(&mut self) -> Result<TimelineState, TimelineSessionError> {
        let store = DirProjectStore::open(&self.root);
        let file_pending = store
            .read_pending_proposal()
            .map_err(|e| TimelineSessionError::Package(e.to_string()))?;
        if file_pending.is_some() {
            self.stage_pending_from_store()?;
            self.reject_staged_proposal()?;
            if self.persists_on_commit() {
                let mut store = DirProjectStore::open(&self.root);
                store
                    .delete_pending_proposal()
                    .map_err(|e| TimelineSessionError::Package(e.to_string()))?;
            }
        } else if self.has_pending_proposal() {
            self.reject_staged_proposal()?;
        }
        Ok(self.state())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumen_ir::{
        Background, BackgroundKind, Canvas, CursorStyle, Generator, Manifest, Material,
        MaterialKind, PendingProposal, ProjectIr, SCHEMA_VERSION, Segment, SegmentAnchor,
        Telemetry, TimeUs, Track, TrackKind, Transcript, sha256,
    };
    use std::collections::BTreeMap;

    #[test]
    fn read_only_session_never_mutates_disk_on_accept_or_reject_pending() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("media")).unwrap();
        std::fs::create_dir_all(root.join("telemetry")).unwrap();
        std::fs::write(root.join("media/screen-000.mp4"), b"v").unwrap();
        std::fs::write(root.join("telemetry/input.jsonl"), b"").unwrap();
        std::fs::write(root.join("telemetry/semantic.jsonl"), b"").unwrap();

        let ir = ProjectIr {
            schema_version: SCHEMA_VERSION,
            project_id: "ro-sample".into(),
            canvas: Canvas {
                width: 1920,
                height: 1080,
                fps: 60,
                aspect: "16:9".into(),
                background: Background {
                    kind: BackgroundKind::Gradient,
                    angle_deg: 135,
                    stops: vec!["#000000".into(), "#111111".into()],
                },
                padding_ratio: 0.0,
                corner_radius_px: 0.0,
                shadow_intensity: 0.0,
                framing_mode: None,
            },
            materials: BTreeMap::from([(
                "m_screen".into(),
                Material {
                    kind: MaterialKind::ScreenVideo,
                    rel_path: "media/screen-000.mp4".into(),
                    duration_us: TimeUs(5_000_000),
                    origin_us: TimeUs(0),
                    width: Some(1920),
                    height: Some(1080),
                    sample_rate: None,
                    channels: None,
                    has_cursor_baked: Some(false),
                },
            )]),
            tracks: vec![
                Track {
                    id: "t_main".into(),
                    kind: TrackKind::MainVideo,
                    segments: vec![Segment {
                        id: "seg_0".into(),
                        anchor: SegmentAnchor::Media {
                            material_id: "m_screen".into(),
                            source: [TimeUs(0), TimeUs(5_000_000)],
                            speed: 1.0,
                        },
                        payload: lumen_ir::Payload::Plain,
                    }],
                },
                Track {
                    id: "t_step".into(),
                    kind: TrackKind::Step,
                    segments: vec![Segment {
                        id: "p1".into(),
                        anchor: SegmentAnchor::Derived {
                            anchor: lumen_ir::SourceAnchor {
                                material_id: "m_screen".into(),
                                source: [TimeUs(0), TimeUs(1_000_000)],
                                kind: lumen_ir::AnchorKind::Source,
                            },
                        },
                        payload: lumen_ir::Payload::Step {
                            title: "Original".into(),
                            click_ids: Vec::new(),
                        },
                    }],
                },
            ],
            telemetry: Telemetry {
                input: "telemetry/input.jsonl".into(),
                semantic: "telemetry/semantic.jsonl".into(),
            },
            transcript: Transcript {
                rel_path: "transcript/raw.json".into(),
                engine: String::new(),
                model: String::new(),
            },
            cursor: CursorStyle {
                visible: true,
                smoothing: 0.5,
                size_scale: 1.0,
                click_ripple: false,
            },
            markers: Vec::new(),
        };
        let mut store = DirProjectStore::open(root);
        store.save(&ir).unwrap();
        let manifest = Manifest {
            schema_version: SCHEMA_VERSION,
            generator: Generator {
                name: "test".into(),
                version: "0.1.0".into(),
            },
            encoder_profile: BTreeMap::new(),
            files: BTreeMap::from([
                ("media/screen-000.mp4".into(), sha256(b"v")),
                ("telemetry/input.jsonl".into(), sha256(b"")),
                ("telemetry/semantic.jsonl".into(), sha256(b"")),
            ]),
        };
        store
            .write_atomic("manifest.json", &serde_json::to_vec(&manifest).unwrap())
            .unwrap();
        let fp = ir.project_fingerprint();
        let tx = lumen_ir::Transaction {
            policy: ApplyPolicy::Proposal,
            expected_project: Some(fp.clone()),
            expected_context: None,
            summary: "rename step".into(),
            commands: vec![lumen_ir::Command::SetStepTitle {
                step_id: "p1".into(),
                new_title: "Mutated".into(),
            }],
        };
        let pending = PendingProposal::new(tx, "0.1.0".into(), 1, fp.as_str());
        store.write_pending_proposal(&pending).unwrap();
        let orig_project_json = std::fs::read(root.join("project.json")).unwrap();
        let orig_pending_json = std::fs::read(root.join(lumen_ir::PENDING_PROPOSAL_PATH)).unwrap();

        let mut ro = TimelineSession::open_package(root).unwrap();
        ro.accept_pending().unwrap();
        assert_eq!(
            std::fs::read(root.join("project.json")).unwrap(),
            orig_project_json,
            "read-only sample project.json must not be modified"
        );
        assert_eq!(
            std::fs::read(root.join(lumen_ir::PENDING_PROPOSAL_PATH)).unwrap(),
            orig_pending_json,
            "read-only sample pending proposal must not be deleted"
        );
    }
}
