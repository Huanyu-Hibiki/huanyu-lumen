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
    #[error("timeline session feature not implemented yet: {0}")]
    NotImplemented(&'static str),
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

/// Read-only access for view-layer helpers (project math single truth).
impl TimelineSession {
    pub(crate) fn session_ir(&self) -> &lumen_ir::ProjectIr {
        self.session.ir()
    }

    pub fn ir_snapshot(&self) -> lumen_ir::ProjectIr {
        self.session.ir().clone()
    }

    /// Projects a material source instant onto the timeline (test seam).
    pub fn project_source_to_timeline(&self, material_id: &str, source_us: i64) -> Option<i64> {
        lumen_ir::project_source_to_timeline(
            self.session.ir(),
            material_id,
            lumen_ir::TimeUs(source_us),
        )
        .map(|t| t.0)
    }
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

    /// Timeline drag drop handler (M1-3 slice 5): derives the insertion
    /// index from the drop pixel position with 8 px magnet snapping —
    /// px→time→snap→index all in Rust (single truth; the frontend sends
    /// only the drop pixel + viewport). Reorders within the main track.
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

        // Other segments' projected boundaries (start and end), for magnet.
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

        // px → time → 8 px magnet (Rust single truth).
        let t_drop = view.time_at_px(drop_px);
        let snapped = view.snap_us(t_drop, &boundaries);

        // Insertion index: other segments fully at-or-before the snapped time.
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
        self.move_segment(segment_id, index)
    }

    /// Inserts a `user_manual`-locked zoom cue from a normalized marquee rect.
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

    /// Switches the layout of the first camera segment (`pip_auto_avoid`,
    /// `pip_fixed`, `fullscreen`, or `hidden`).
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

    /// Edits a subtitle cue's text (CAS-guarded, immediate-safe in the IR).
    pub fn set_subtitle_text(
        &mut self,
        cue_id: &str,
        expected_text: Option<&str>,
        new_text: &str,
    ) -> Result<TimelineState, TimelineSessionError> {
        self.commit(Command::SetSubtitleText {
            cue_id: cue_id.into(),
            expected_text: expected_text.map(str::to_owned),
            new_text: new_text.into(),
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
