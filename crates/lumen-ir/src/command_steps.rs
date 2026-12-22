//! Transcript pause detection and `step` editing commands extracted from
//! [`crate::command_ripple`] to keep every module under 400 lines.

use serde::{Deserialize, Serialize};

use crate::error::IrError;
use crate::model::{ProjectIr, Segment, SegmentAnchor, Track, TrackKind};
use crate::payload::Payload;
use crate::projection::{project_source_to_timeline, timeline_duration};
use crate::time::TimeUs;

/// Default minimum silence gap reported by [`detect_transcript_pauses`] (0.8 s).
pub const DEFAULT_MIN_PAUSE_US: i64 = 800_000;

/// Silent gap between active subtitle cues on the projected Timeline Time axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptPause {
    pub timeline_range: [TimeUs; 2],
    pub duration_us: TimeUs,
}

/// Detects silent gaps `>= min_pause_us` across the projected timeline `[0, timeline_duration]`.
pub fn detect_transcript_pauses(ir: &ProjectIr, min_pause_us: i64) -> Vec<TranscriptPause> {
    let max_tl = timeline_duration(ir).0.max(0);
    if max_tl == 0 || min_pause_us <= 0 {
        return Vec::new();
    }
    let mut spans: Vec<(i64, i64)> = Vec::new();
    if let Some(track) = ir.track(TrackKind::Subtitle) {
        for seg in &track.segments {
            let SegmentAnchor::Derived { anchor } = &seg.anchor else {
                continue;
            };
            let (Some(a), Some(b)) = (
                project_source_to_timeline(ir, &anchor.material_id, anchor.source[0]),
                project_source_to_timeline(ir, &anchor.material_id, anchor.source[1]),
            ) else {
                continue;
            };
            let s = a.0.clamp(0, max_tl);
            let e = b.0.clamp(0, max_tl);
            if e > s {
                spans.push((s, e));
            }
        }
    }
    spans.sort_unstable();
    let mut merged: Vec<(i64, i64)> = Vec::new();
    for (s, e) in spans {
        if let Some(last) = merged.last_mut()
            && s <= last.1
        {
            last.1 = last.1.max(e);
        } else {
            merged.push((s, e));
        }
    }
    let mut pauses = Vec::new();
    let mut cursor = 0_i64;
    for (s, e) in merged {
        if s - cursor >= min_pause_us {
            pauses.push(TranscriptPause {
                timeline_range: [TimeUs(cursor), TimeUs(s)],
                duration_us: TimeUs(s - cursor),
            });
        }
        cursor = cursor.max(e);
    }
    if max_tl - cursor >= min_pause_us {
        pauses.push(TranscriptPause {
            timeline_range: [TimeUs(cursor), TimeUs(max_tl)],
            duration_us: TimeUs(max_tl - cursor),
        });
    }
    pauses
}

fn check_step_bounds(
    ir: &ProjectIr,
    id: &str,
    mat_id: &str,
    source: [TimeUs; 2],
) -> Result<(), IrError> {
    let invalid = |reason: &'static str| IrError::InvalidStep {
        segment_id: id.to_owned(),
        reason,
    };
    let mat = ir
        .materials
        .get(mat_id)
        .ok_or_else(|| invalid("unknown material id"))?;
    if source[0].0 < 0 || source[1].0 <= source[0].0 || source[1].0 > mat.duration_us.0 {
        return Err(invalid("step source range out of bounds"));
    }
    Ok(())
}

pub(crate) fn upsert_step(ir: &mut ProjectIr, segment: &Segment) -> Result<(), IrError> {
    let invalid = |reason: &'static str| IrError::InvalidStep {
        segment_id: segment.id.clone(),
        reason,
    };
    if !matches!(segment.payload, Payload::Step { .. }) {
        return Err(invalid("payload must be a step"));
    }
    let SegmentAnchor::Derived { anchor } = &segment.anchor else {
        return Err(invalid("step must carry a source anchor"));
    };
    check_step_bounds(ir, &segment.id, &anchor.material_id, anchor.source)?;
    if let Some(track) = ir.track_mut(TrackKind::Step) {
        match track.segments.iter_mut().find(|s| s.id == segment.id) {
            Some(existing) => *existing = segment.clone(),
            None => track.segments.push(segment.clone()),
        }
    } else {
        ir.tracks.push(Track {
            id: "t_step".into(),
            kind: TrackKind::Step,
            segments: vec![segment.clone()],
        });
    }
    Ok(())
}

pub(crate) fn set_step_range(
    ir: &mut ProjectIr,
    step_id: &str,
    source: [TimeUs; 2],
) -> Result<(), IrError> {
    let mat_id = {
        let seg = ir.segment(step_id).ok_or_else(|| IrError::UnknownSegment {
            segment_id: step_id.to_owned(),
        })?;
        if !matches!(seg.payload, Payload::Step { .. }) {
            return Err(IrError::WrongSegmentKind {
                segment_id: step_id.to_owned(),
                expected: "step",
            });
        }
        let SegmentAnchor::Derived { anchor } = &seg.anchor else {
            return Err(IrError::InvalidStep {
                segment_id: step_id.to_owned(),
                reason: "step must carry a source anchor",
            });
        };
        anchor.material_id.clone()
    };
    check_step_bounds(ir, step_id, &mat_id, source)?;
    if let Some(SegmentAnchor::Derived { anchor }) = ir.segment_mut(step_id).map(|s| &mut s.anchor)
    {
        anchor.source = source;
    }
    Ok(())
}
