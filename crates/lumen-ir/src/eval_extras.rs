//! Camera and annotation evaluation helpers split from [`crate::eval`] to
//! keep every source file under 400 lines.

use crate::framing::{PipCorner, PipLayout, WEBCAM_DWELL_HYSTERESIS_US};
use crate::model::{AnchorKind, ProjectIr, Segment, SegmentAnchor, SourceAnchor, TrackKind};
use crate::payload::{AnnotationKind, Payload};
use crate::projection::segment_timeline_length;
use crate::time::TimeUs;

const SUBTITLE_SAFE_BOTTOM: f32 = 0.85;

/// Resolved webcam overlay request for a single frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EvaluatedCamera {
    pub preferred: PipCorner,
    pub dwell_us: TimeUs,
    pub layout: PipLayout,
    pub mirror: bool,
    pub circular: bool,
    pub cutout: bool,
    pub source_us: TimeUs,
}

/// Resolved active annotation overlay on `TrackKind::Annotation` for one frame.
#[derive(Debug, Clone, PartialEq)]
pub struct EvaluatedAnnotation {
    pub kind: AnnotationKind,
    pub rect: [f32; 4],
    pub color: String,
    pub strength: f32,
}

/// Evaluates all active annotations on `material_id` at `source_us`.
pub fn eval_annotations(
    ir: &ProjectIr,
    material_id: &str,
    source_us: TimeUs,
) -> Vec<EvaluatedAnnotation> {
    let Some(track) = ir.track(TrackKind::Annotation) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for seg in &track.segments {
        let (
            SegmentAnchor::Derived { anchor },
            Payload::Annotation {
                kind,
                rect,
                color,
                strength,
            },
        ) = (&seg.anchor, &seg.payload)
        else {
            continue;
        };
        if anchor.material_id == material_id
            && source_us.0 >= anchor.source[0].0
            && source_us.0 <= anchor.source[1].0
        {
            out.push(EvaluatedAnnotation {
                kind: *kind,
                rect: *rect,
                color: color.clone(),
                strength: *strength,
            });
        }
    }
    out
}

/// Builds a clamped annotation segment anchored strictly in `Source Time`.
pub fn annotation_from_rect(
    id: impl Into<String>,
    material_id: impl Into<String>,
    source: [TimeUs; 2],
    kind: AnnotationKind,
    rect: [f32; 4],
    color: impl Into<String>,
    strength: f32,
) -> Segment {
    let clamped = match kind {
        AnnotationKind::Blur | AnnotationKind::Mosaic | AnnotationKind::Highlight => {
            let x = rect[0].clamp(0.0, 1.0);
            let y = rect[1].clamp(0.0, 1.0);
            let w = rect[2].clamp(0.0, 1.0 - x);
            let h = rect[3].clamp(0.0, 1.0 - y);
            [x, y, w, h]
        }
        AnnotationKind::Arrow => [
            rect[0].clamp(0.0, 1.0),
            rect[1].clamp(0.0, 1.0),
            rect[2].clamp(0.0, 1.0),
            rect[3].clamp(0.0, 1.0),
        ],
    };
    Segment {
        id: id.into(),
        anchor: SegmentAnchor::Derived {
            anchor: SourceAnchor {
                kind: AnchorKind::Source,
                material_id: material_id.into(),
                source,
            },
        },
        payload: Payload::Annotation {
            kind,
            rect: clamped,
            color: color.into(),
            strength: strength.clamp(0.05, 1.0),
        },
    }
}

/// Evaluates the active webcam overlay on `TrackKind::Camera` at `timeline_us`.
pub fn eval_camera(ir: &ProjectIr, timeline_us: TimeUs) -> Option<EvaluatedCamera> {
    if timeline_us.0 < 0 {
        return None;
    }
    let track = ir.track(TrackKind::Camera)?;
    let last_idx = track.segments.len().checked_sub(1);
    let mut cursor_us = 0_i64;
    for (idx, seg) in track.segments.iter().enumerate() {
        let SegmentAnchor::Media { source, speed, .. } = &seg.anchor else {
            continue;
        };
        let dur = segment_timeline_length(*source, *speed);
        let inside = if Some(idx) == last_idx {
            timeline_us.0 >= cursor_us && timeline_us.0 <= cursor_us + dur
        } else {
            timeline_us.0 >= cursor_us && timeline_us.0 < cursor_us + dur
        };
        if inside {
            let Payload::Camera {
                layout,
                shape,
                mirror,
                size,
                margin,
                cutout,
            } = &seg.payload
            else {
                return None;
            };
            let source_us = TimeUs(
                source[0]
                    .0
                    .saturating_add(((timeline_us.0 - cursor_us) as f64 * speed).round() as i64)
                    .clamp(source[0].0, source[1].0),
            );
            let circular = shape == "circle";
            return match layout.as_str() {
                "hidden" => None,
                "pip_auto_avoid" => Some(EvaluatedCamera {
                    preferred: PipCorner::BottomRight,
                    dwell_us: TimeUs(WEBCAM_DWELL_HYSTERESIS_US),
                    layout: PipLayout {
                        size: *size,
                        margin: *margin,
                        subtitle_safe_bottom: SUBTITLE_SAFE_BOTTOM,
                    },
                    mirror: *mirror,
                    circular,
                    cutout: *cutout,
                    source_us,
                }),
                "pip_fixed" => Some(EvaluatedCamera {
                    preferred: PipCorner::BottomRight,
                    dwell_us: TimeUs(0),
                    layout: PipLayout {
                        size: *size,
                        margin: *margin,
                        subtitle_safe_bottom: SUBTITLE_SAFE_BOTTOM,
                    },
                    mirror: *mirror,
                    circular,
                    cutout: *cutout,
                    source_us,
                }),
                "fullscreen" => Some(EvaluatedCamera {
                    preferred: PipCorner::TopLeft,
                    dwell_us: TimeUs(0),
                    layout: PipLayout {
                        size: 1.0,
                        margin: 0.0,
                        subtitle_safe_bottom: 1.0,
                    },
                    mirror: *mirror,
                    circular: false,
                    cutout: *cutout,
                    source_us,
                }),
                _ => None,
            };
        }
        cursor_us += dur;
    }
    None
}
