//! Timeline session service (M1-3 slice 3): owns the `EditorSession` for
//! the shell's timeline UI. Tauri commands call into it; the gesture→
//! command translation and the magnet math stay in [`crate::timeline`].
//!
//! Contract (tested against the real sample package fixture): open →
//! split → delete → speed → undo/redo, with the state snapshot the
//! frontend renders from. The edit semantics themselves are pinned in
//! `crates/lumen-ir/tests/commands_timeline.rs`; this layer only owns
//! packaging (open), staging+accept, and the state projection.

use std::path::Path;

use lumen_ir::{
    ApplyPolicy, Command, DirProjectStore, EditorSession, ProjectStore, TimeUs, Transaction,
    project_source_to_timeline, timeline_duration,
};
use serde::Serialize;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum TimelineSessionError {
    #[error("package: {0}")]
    Package(String),
    #[error("edit rejected: {0}")]
    Rejected(String),
}

/// One segment as the timeline renders it: projected timeline position and
/// width in µs (single truth = the IR projection functions). Absent cues
/// (anchor cut out of the timeline) carry `None` and are skipped by the view.
#[derive(Debug, Serialize)]
pub struct SegmentView {
    pub id: String,
    pub kind: String,
    pub timeline_x_us: i64,
    pub timeline_w_us: i64,
    pub speed: f64,
}

#[derive(Debug, Serialize)]
pub struct TrackView {
    pub id: String,
    pub kind: String,
    pub segments: Vec<SegmentView>,
}

/// Snapshot the frontend timeline renders from. `ir` is the serde view of
/// the ProjectIr (tracks/segments/anchors verbatim); `tracks` is the
/// projected view (Rust projection functions — the frontend copies no math);
/// the summary fields are what the UI chrome needs.
#[derive(Debug, Serialize)]
pub struct TimelineState {
    pub ir: serde_json::Value,
    pub tracks: Vec<TrackView>,
    pub duration_us: i64,
    pub undo_depth: usize,
    pub can_redo: bool,
}

pub struct TimelineSession {
    session: EditorSession,
}

impl TimelineSession {
    /// Opens the `.lumenproj` directory at `root` (manifest + project.json
    /// verified by the M0-3 package seam).
    pub fn open_package(root: &Path) -> Result<Self, TimelineSessionError> {
        let store = DirProjectStore::open(root);
        let stored = store
            .load()
            .map_err(|e| TimelineSessionError::Package(e.to_string()))?;
        Ok(Self {
            session: EditorSession::new(stored.ir),
        })
    }

    /// Current state snapshot for the frontend.
    pub fn state(&self) -> TimelineState {
        let ir = self.session.ir();
        let ir_json = serde_json::to_value(ir).unwrap_or(serde_json::Value::Null);
        let tracks: Vec<TrackView> = ir
            .tracks
            .iter()
            .map(|track| TrackView {
                id: track.id.clone(),
                kind: serde_json::to_value(track.kind)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .unwrap_or_default(),
                segments: track
                    .segments
                    .iter()
                    .map(|seg| {
                        let (material_id, source, speed) = match &seg.anchor {
                            lumen_ir::SegmentAnchor::Media {
                                material_id,
                                source,
                                speed,
                            } => (material_id.clone(), *source, *speed),
                            lumen_ir::SegmentAnchor::Derived { anchor } => {
                                (anchor.material_id.clone(), anchor.source, 1.0_f64)
                            }
                        };
                        // Projection single truth: the IR functions place
                        // both media and derived segments on the timeline.
                        let (x, w) = match (
                            project_source_to_timeline(ir, &material_id, source[0]),
                            project_source_to_timeline(ir, &material_id, source[1]),
                        ) {
                            (Some(x0), Some(x1)) => (x0.0, (x1.0 - x0.0).abs()),
                            _ => (0, 0), // absent from the timeline
                        };
                        let kind = match &seg.payload {
                            lumen_ir::Payload::Zoom { .. } => "zoom",
                            lumen_ir::Payload::Subtitle { .. } => "subtitle",
                            lumen_ir::Payload::Step { .. } => "step",
                            _ => "media",
                        };
                        SegmentView {
                            id: seg.id.clone(),
                            kind: kind.into(),
                            timeline_x_us: x,
                            timeline_w_us: w,
                            speed,
                        }
                    })
                    .collect(),
            })
            .collect();
        TimelineState {
            ir: ir_json,
            tracks,
            duration_us: timeline_duration(ir).0,
            undo_depth: self.session.undo_depth(),
            can_redo: self.session.can_redo(),
        }
    }

    fn commit(&mut self, command: Command) -> Result<(), TimelineSessionError> {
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

    /// Splits the main-video segment containing `t_us`.
    pub fn split(&mut self, t_us: i64) -> Result<TimelineState, TimelineSessionError> {
        self.commit(Command::SplitMainAt {
            timeline_us: TimeUs(t_us),
        })?;
        Ok(self.state())
    }

    /// Deletes a segment (ripple per the IR semantics).
    pub fn delete(&mut self, segment_id: &str) -> Result<TimelineState, TimelineSessionError> {
        self.commit(Command::DeleteSegment {
            segment_id: segment_id.into(),
        })?;
        Ok(self.state())
    }

    /// Reorders a segment within its track (timeline drag).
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

    /// Sets a segment's constant speed.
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

#[cfg(test)]
mod contract {
    //! Integration contract on the REAL sample package (fixture discipline:
    //! `.scratch/samples/...`, regenerate via `cargo run --release -p xtask
    //! -- sample gen` — same as the decoder tests).

    use super::*;

    fn sample_root() -> &'static str {
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../.scratch/samples/lumen-sample.lumenproj"
        )
    }

    #[test]
    fn opens_real_sample_package_with_manifest_truth() {
        let session = TimelineSession::open_package(sample_root().as_ref()).expect("open");
        let state = session.state();
        assert_eq!(state.duration_us, 30_000_000, "manifest: 30 s sample");
        let tracks = state.ir["tracks"].as_array().expect("tracks array");
        assert_eq!(
            tracks.len(),
            6,
            "§5.2 layout: main/camera/audio/zoom/sub/step"
        );
    }

    #[test]
    fn split_delete_speed_undo_redo_edit_flow() {
        let mut session = TimelineSession::open_package(sample_root().as_ref()).expect("open");

        // Split at 10 s: main track gains the right half.
        let state = session.split(10_000_000).expect("split");
        assert_eq!(state.duration_us, 30_000_000, "split preserves duration");
        let main = state.ir["tracks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["kind"] == "main_video")
            .expect("main track");
        assert_eq!(main["segments"].as_array().expect("segments").len(), 2);

        // Delete the right half: main track back to one 10 s segment.
        let right_id = main["segments"][1]["id"]
            .as_str()
            .expect("right id")
            .to_owned();
        let state = session.delete(&right_id).expect("delete");
        assert_eq!(
            state.duration_us, 10_000_000,
            "ripple shortens the timeline"
        );

        // Constant speed 2× on the remaining 10 s → 5 s timeline.
        let left_id = state.ir["tracks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["kind"] == "main_video")
            .expect("main track")["segments"][0]["id"]
            .as_str()
            .expect("left id")
            .to_owned();
        let state = session.set_speed(&left_id, 2.0).expect("set speed");
        assert_eq!(state.duration_us, 5_000_000, "10 s @ 2× = 5 s");

        // Undo ×3 walks back to the opened state; redo re-lands the split.
        session.undo().expect("undo speed");
        session.undo().expect("undo delete");
        session.undo().expect("undo split");
        let state = session.state();
        assert_eq!(
            state.duration_us, 30_000_000,
            "three undos restore the open state"
        );
        let state = session.redo().expect("redo split");
        assert_eq!(state.duration_us, 30_000_000, "redo lands the split again");
    }

    #[test]
    fn delete_unknown_segment_is_rejected() {
        let mut session = TimelineSession::open_package(sample_root().as_ref()).expect("open");
        let err = session.delete("nope").expect_err("unknown id rejected");
        assert!(err.to_string().contains("unknown segment"));
    }
}
