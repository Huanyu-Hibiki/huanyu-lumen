//! Camera and annotation evaluation helpers split from [`crate::eval`] to
//! keep every source file under 400 lines.

use crate::framing::{
    NormRect, PipCorner, PipLayout, WEBCAM_DWELL_HYSTERESIS_US, solve_webcam_corner,
};
use crate::model::{AnchorKind, ProjectIr, Segment, SegmentAnchor, SourceAnchor, TrackKind};
use crate::payload::{AnnotationKind, Payload};
use crate::projection::{project_source_to_timeline, segment_timeline_length};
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
    pub split_top: bool,
}

impl EvaluatedCamera {
    /// Returns the canonical `resolve_stage_layout` camera layout key.
    pub fn stage_layout_key(&self) -> &'static str {
        if self.split_top {
            "split_top"
        } else if self.layout.size >= 0.999 && self.layout.margin <= 0.001 {
            "fullscreen"
        } else {
            "pip_auto_avoid"
        }
    }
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

fn zoom_focus_rect_at(ir: &ProjectIr, screen_id: &str, timeline_us: i64) -> NormRect {
    let Some(src) =
        crate::projection::project_timeline_to_source(ir, screen_id, TimeUs(timeline_us))
    else {
        return NormRect {
            x: 0.0,
            y: 0.0,
            w: 0.0,
            h: 0.0,
        };
    };
    let z = crate::eval::eval_zoom(ir, screen_id, src);
    if z.scale <= 1.0 + 1e-4 {
        NormRect {
            x: 0.0,
            y: 0.0,
            w: 0.0,
            h: 0.0,
        }
    } else {
        let s = z.scale.max(1e-6);
        NormRect {
            x: z.center_x - 0.5 / s,
            y: z.center_y - 0.5 / s,
            w: 1.0 / s,
            h: 1.0 / s,
        }
    }
}

/// Deterministic O(cues) 400 ms temporal hysteresis for `pip_auto_avoid`.
/// Walks constant-cue intervals across `[0, timeline_us]` so live preview and
/// offscreen export pick the exact same corner on every frame.
pub fn resolve_pip_auto_corner(
    ir: &ProjectIr,
    timeline_us: TimeUs,
    layout: PipLayout,
) -> PipCorner {
    let end_us = timeline_us.0.max(0);
    let Some(screen_id) = ir
        .materials
        .iter()
        .find(|(_, m)| m.kind == crate::model::MaterialKind::ScreenVideo)
        .map(|(id, _)| id.as_str())
    else {
        return PipCorner::BottomRight;
    };
    let mut bounds = vec![0_i64, end_us];
    if let Some(zoom_track) = ir.track(TrackKind::Zoom) {
        for seg in &zoom_track.segments {
            if let SegmentAnchor::Derived { anchor } = &seg.anchor
                && anchor.material_id == screen_id
            {
                for src in anchor.source {
                    if let Some(tl) = project_source_to_timeline(ir, screen_id, src)
                        && tl.0 > 0
                        && tl.0 < end_us
                    {
                        bounds.push(tl.0);
                    }
                }
            }
        }
    }
    if let Some(sub_track) = ir.track(TrackKind::Subtitle) {
        for seg in &sub_track.segments {
            if let SegmentAnchor::Derived { anchor } = &seg.anchor {
                for src in anchor.source {
                    if let Some(tl) = project_source_to_timeline(ir, &anchor.material_id, src)
                        && tl.0 > 0
                        && tl.0 < end_us
                    {
                        bounds.push(tl.0);
                    }
                }
            }
        }
    }
    bounds.sort_unstable();
    bounds.dedup();

    let mut corner = PipCorner::BottomRight;
    let mut obstructed_since: Option<i64> = None;
    for pair in bounds.windows(2) {
        let (t0, t1) = (pair[0], pair[1]);
        if t1 <= t0 {
            continue;
        }
        let mid = t0 + (t1 - t0) / 2;
        let focus = zoom_focus_rect_at(ir, screen_id, mid);
        // Subtitle safe zone is handled directly by solve_webcam_corner.
        let desired =
            solve_webcam_corner(focus, &layout, corner, TimeUs(WEBCAM_DWELL_HYSTERESIS_US));
        if desired != corner {
            let since = *obstructed_since.get_or_insert(t0);
            if t1 - since >= WEBCAM_DWELL_HYSTERESIS_US {
                corner = desired;
                obstructed_since = None;
            }
        } else {
            obstructed_since = None;
        }
    }
    corner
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
        let SegmentAnchor::Media {
            material_id,
            source,
            speed,
        } = &seg.anchor
        else {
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
            if layout == "split_top"
                && !ir
                    .materials
                    .get(material_id)
                    .is_some_and(|m| m.kind == crate::model::MaterialKind::CameraVideo)
            {
                return None;
            }
            let source_us = TimeUs(
                source[0]
                    .0
                    .saturating_add(((timeline_us.0 - cursor_us) as f64 * speed).round() as i64)
                    .clamp(source[0].0, source[1].0),
            );
            let circular = shape == "circle";
            return match layout.as_str() {
                "hidden" => None,
                "split_top" if ir.canvas.aspect == "9:16" => Some(EvaluatedCamera {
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
                    split_top: true,
                }),
                "pip_auto_avoid" | "split_top" => {
                    let pip_layout = PipLayout {
                        size: *size,
                        margin: *margin,
                        subtitle_safe_bottom: SUBTITLE_SAFE_BOTTOM,
                    };
                    let preferred = resolve_pip_auto_corner(ir, timeline_us, pip_layout);
                    Some(EvaluatedCamera {
                        preferred,
                        dwell_us: TimeUs(0),
                        layout: pip_layout,
                        mirror: *mirror,
                        circular,
                        cutout: *cutout,
                        source_us,
                        split_top: false,
                    })
                }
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
                    split_top: false,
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
                    split_top: false,
                }),
                _ => None,
            };
        }
        cursor_us += dur;
    }
    None
}
