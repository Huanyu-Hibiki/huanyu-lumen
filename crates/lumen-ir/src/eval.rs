//! Pure frame-state evaluation from a [`ProjectIr`]: resolves the active
//! spring/eased zoom camera and webcam PiP configuration for a timestamp so
//! live preview and offscreen export share one truth (预览 ≡ 导出).

use crate::framing::{
    EASING_IN_US, EASING_OUT_US, NormRect, PipCorner, PipLayout, SCALE_MAX, SCALE_MIN,
    VIEWPORT_FILL, WEBCAM_DWELL_HYSTERESIS_US,
};
use crate::model::{AnchorKind, ProjectIr, Segment, SegmentAnchor, SourceAnchor, TrackKind};
use crate::payload::{AnnotationKind, Payload, ZoomOrigin};
use crate::projection::segment_timeline_length;
use crate::time::TimeUs;

const SUBTITLE_SAFE_BOTTOM: f32 = 0.85;

/// Resolved camera crop for a single frame (source UV centre + scale).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EvaluatedZoom {
    pub center_x: f32,
    pub center_y: f32,
    pub scale: f32,
}

impl EvaluatedZoom {
    pub const IDENTITY: Self = Self {
        center_x: 0.5,
        center_y: 0.5,
        scale: 1.0,
    };
}

impl Default for EvaluatedZoom {
    fn default() -> Self {
        Self::IDENTITY
    }
}

/// Resolved webcam overlay request for a single frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EvaluatedCamera {
    pub preferred: PipCorner,
    pub dwell_us: TimeUs,
    pub layout: PipLayout,
}

/// Resolved active subtitle cue and currently spoken word index for one frame.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EvaluatedSubtitle {
    pub cue_id: String,
    pub text: String,
    pub words: Vec<String>,
    pub active_word_index: Option<usize>,
}

/// Evaluates the active subtitle cue on `TrackKind::Subtitle` at `timeline_us`.
pub fn eval_subtitle(ir: &ProjectIr, timeline_us: TimeUs) -> Option<EvaluatedSubtitle> {
    let max_tl = crate::projection::timeline_duration(ir).0.max(0);
    if timeline_us.0 < 0 || timeline_us.0 > max_tl {
        return None;
    }
    let track = ir.track(TrackKind::Subtitle)?;
    for seg in &track.segments {
        let (SegmentAnchor::Derived { anchor }, Payload::Subtitle { text, words }) =
            (&seg.anchor, &seg.payload)
        else {
            continue;
        };
        let (Some(start_tl), Some(end_tl)) = (
            crate::projection::project_source_to_timeline(
                ir,
                &anchor.material_id,
                anchor.source[0],
            ),
            crate::projection::project_source_to_timeline(
                ir,
                &anchor.material_id,
                anchor.source[1],
            ),
        ) else {
            continue;
        };
        let start = start_tl.0.clamp(0, max_tl);
        let end = end_tl.0.clamp(0, max_tl);
        if end <= start {
            continue;
        }
        let in_cue = timeline_us.0 >= start
            && (timeline_us.0 < end || (timeline_us.0 == end && end == max_tl));
        if !in_cue {
            continue;
        }
        let src_us =
            crate::projection::project_timeline_to_source(ir, &anchor.material_id, timeline_us)
                .map(|t| t.0)
                .unwrap_or_else(|| {
                    let s0 = anchor.source[0].0;
                    let s1 = anchor.source[1].0;
                    let frac = (timeline_us.0 - start) as i128;
                    s0 + ((s1 - s0) as i128 * frac / (end - start).max(1) as i128) as i64
                });
        let last_word = words.len().checked_sub(1);
        let active_word_index = words.iter().enumerate().position(|(idx, w)| {
            src_us >= w.source[0].0
                && (src_us < w.source[1].0 || (src_us == w.source[1].0 && Some(idx) == last_word))
        });
        return Some(EvaluatedSubtitle {
            cue_id: seg.id.clone(),
            text: text.clone(),
            words: words.iter().map(|w| w.word.clone()).collect(),
            active_word_index,
        });
    }
    None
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

/// Builds a `user_manual`-locked zoom cue from a normalized canvas marquee rect.
pub fn manual_zoom_from_rect(
    id: impl Into<String>,
    material_id: impl Into<String>,
    source: [TimeUs; 2],
    rect: NormRect,
) -> Segment {
    let x = rect.x.clamp(0.0, 1.0);
    let y = rect.y.clamp(0.0, 1.0);
    let w = rect.w.clamp(0.0, 1.0 - x);
    let h = rect.h.clamp(0.0, 1.0 - y);
    let scale = (VIEWPORT_FILL / w.max(h).max(0.05)).clamp(SCALE_MIN, SCALE_MAX);
    Segment {
        id: id.into(),
        anchor: SegmentAnchor::Derived {
            anchor: SourceAnchor {
                kind: AnchorKind::Source,
                material_id: material_id.into(),
                source,
            },
        },
        payload: Payload::Zoom {
            rect: [x, y, w, h],
            scale,
            easing_in_us: TimeUs(EASING_IN_US),
            easing_out_us: TimeUs(EASING_OUT_US),
            origin: ZoomOrigin::UserManual,
        },
    }
}

fn smoothstep(u: f32) -> f32 {
    let t = u.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

struct ActiveZoom {
    is_manual: bool,
    source: [TimeUs; 2],
    rect: [f32; 4],
    scale: f32,
    ease_in: TimeUs,
    ease_out: TimeUs,
}

/// Evaluates the active zoom state on `material_id` at `source_us`.
/// Overlapping cues prefer `UserManual` over `SemanticAuto` (latest wins on ties).
pub fn eval_zoom(ir: &ProjectIr, material_id: &str, source_us: TimeUs) -> EvaluatedZoom {
    let Some(track) = ir.track(TrackKind::Zoom) else {
        return EvaluatedZoom::IDENTITY;
    };
    let mut best: Option<ActiveZoom> = None;
    for seg in &track.segments {
        let (
            SegmentAnchor::Derived { anchor },
            Payload::Zoom {
                rect,
                scale,
                easing_in_us,
                easing_out_us,
                origin,
            },
        ) = (&seg.anchor, &seg.payload)
        else {
            continue;
        };
        if anchor.material_id != material_id
            || source_us.0 < anchor.source[0].0
            || source_us.0 > anchor.source[1].0
        {
            continue;
        }
        let is_manual = *origin == ZoomOrigin::UserManual;
        let replace = match &best {
            None => true,
            Some(prev) => is_manual || !prev.is_manual,
        };
        if replace {
            best = Some(ActiveZoom {
                is_manual,
                source: anchor.source,
                rect: *rect,
                scale: *scale,
                ease_in: *easing_in_us,
                ease_out: *easing_out_us,
            });
        }
    }

    let Some(ActiveZoom {
        source: [start, end],
        rect,
        scale: target_scale,
        ease_in,
        ease_out,
        ..
    }) = best
    else {
        return EvaluatedZoom::IDENTITY;
    };
    let span = (end.0 - start.0).max(0);
    if span == 0 || target_scale <= 1.0 {
        return EvaluatedZoom::IDENTITY;
    }
    let in_eff = ease_in.0.max(0).min(span / 2);
    let out_eff = ease_out.0.max(0).min(span - in_eff);
    let elapsed = source_us.0 - start.0;
    let remaining = end.0 - source_us.0;
    let s = if in_eff > 0 && elapsed < in_eff {
        smoothstep(elapsed as f32 / in_eff as f32)
    } else if out_eff > 0 && remaining < out_eff {
        smoothstep(remaining as f32 / out_eff as f32)
    } else {
        1.0
    };

    let scale = 1.0 + (target_scale - 1.0) * s;
    let half = 0.5 / scale.max(1.0);
    let target_cx = (rect[0] + rect[2] * 0.5).clamp(half, 1.0 - half);
    let target_cy = (rect[1] + rect[3] * 0.5).clamp(half, 1.0 - half);
    EvaluatedZoom {
        center_x: (0.5 + (target_cx - 0.5) * s).clamp(half, 1.0 - half),
        center_y: (0.5 + (target_cy - 0.5) * s).clamp(half, 1.0 - half),
        scale,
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
                size,
                margin,
                ..
            } = &seg.payload
            else {
                return None;
            };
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
                }),
                "pip_fixed" => Some(EvaluatedCamera {
                    preferred: PipCorner::BottomRight,
                    dwell_us: TimeUs(0),
                    layout: PipLayout {
                        size: *size,
                        margin: *margin,
                        subtitle_safe_bottom: SUBTITLE_SAFE_BOTTOM,
                    },
                }),
                "fullscreen" => Some(EvaluatedCamera {
                    preferred: PipCorner::TopLeft,
                    dwell_us: TimeUs(0),
                    layout: PipLayout {
                        size: 1.0,
                        margin: 0.0,
                        subtitle_safe_bottom: 1.0,
                    },
                }),
                _ => None,
            };
        }
        cursor_us += dur;
    }
    None
}
