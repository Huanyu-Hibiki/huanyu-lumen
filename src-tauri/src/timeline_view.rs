//! Read-only timeline view projection built from the live `EditorSession` IR.

use lumen_ir::{EditorSession, project_source_to_timeline, timeline_duration};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct SegmentView {
    pub id: String,
    pub kind: String,
    pub label: String,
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

#[derive(Debug, Serialize)]
pub struct TimelineState {
    pub ir: serde_json::Value,
    pub tracks: Vec<TrackView>,
    pub pauses: Vec<lumen_ir::TranscriptPause>,
    pub duration_us: i64,
    pub undo_depth: usize,
    pub can_redo: bool,
}

pub(crate) fn build_state(session: &EditorSession) -> TimelineState {
    let ir = session.ir();
    let ir_json = serde_json::to_value(ir).unwrap_or(serde_json::Value::Null);
    let tracks: Vec<TrackView> = ir
        .tracks
        .iter()
        .map(|track| {
            let mut cursor_us = 0_i64;
            let segments = track
                .segments
                .iter()
                .map(|seg| {
                    let (x, w, speed) = match &seg.anchor {
                        // Media tracks are tightly laid out in order — never
                        // re-derive via closed-interval source lookup (which
                        // collides at shared cut boundaries after reorder).
                        lumen_ir::SegmentAnchor::Media { source, speed, .. } => {
                            let dur = if speed.is_finite() && *speed > 0.0 {
                                (((source[1].0.saturating_sub(source[0].0).max(0)) as f64) / speed)
                                    .round()
                                    .clamp(0.0, i64::MAX as f64)
                                    as i64
                            } else {
                                0
                            };
                            let x0 = cursor_us;
                            cursor_us = cursor_us.saturating_add(dur);
                            (x0, dur, *speed)
                        }
                        lumen_ir::SegmentAnchor::Derived { anchor } => {
                            let (x0, w0) = match (
                                project_source_to_timeline(
                                    ir,
                                    &anchor.material_id,
                                    anchor.source[0],
                                ),
                                project_source_to_timeline(
                                    ir,
                                    &anchor.material_id,
                                    anchor.source[1],
                                ),
                            ) {
                                (Some(a), Some(b)) if b.0 > a.0 => (a.0, b.0 - a.0),
                                _ => (0, 0),
                            };
                            (x0, w0, 1.0_f64)
                        }
                    };
                    let (kind, label) = match &seg.payload {
                        lumen_ir::Payload::Zoom { scale, .. } => ("zoom", format!("{scale:.1}x")),
                        lumen_ir::Payload::Subtitle { text, .. } => {
                            let preview: String = text.chars().take(18).collect();
                            ("subtitle", preview)
                        }
                        lumen_ir::Payload::Step { title, .. } => ("step", title.clone()),
                        lumen_ir::Payload::Annotation { kind, .. } => {
                            ("annotation", format!("{kind:?}").to_lowercase())
                        }
                        _ => ("media", seg.id.clone()),
                    };
                    SegmentView {
                        id: seg.id.clone(),
                        kind: kind.into(),
                        label,
                        timeline_x_us: x,
                        timeline_w_us: w,
                        speed,
                    }
                })
                .collect();
            TrackView {
                id: track.id.clone(),
                kind: serde_json::to_value(track.kind)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .unwrap_or_default(),
                segments,
            }
        })
        .collect();
    TimelineState {
        ir: ir_json,
        tracks,
        pauses: lumen_ir::detect_transcript_pauses(ir, lumen_ir::DEFAULT_MIN_PAUSE_US),
        duration_us: timeline_duration(ir).0,
        undo_depth: session.undo_depth(),
        can_redo: session.can_redo(),
    }
}
