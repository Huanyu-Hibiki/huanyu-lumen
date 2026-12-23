use crate::error::IrError;
use crate::model::{ProjectIr, Segment, SegmentAnchor};
use crate::payload::{AnnotationKind, Payload};

/// Structural checks for a zoom cue before it may enter the zoom track.
pub(crate) fn validate_zoom(ir: &ProjectIr, seg: &Segment) -> Result<(), IrError> {
    let invalid = |reason: &'static str| IrError::InvalidZoom {
        segment_id: seg.id.clone(),
        reason,
    };
    let Payload::Zoom {
        scale,
        easing_in_us,
        easing_out_us,
        ..
    } = &seg.payload
    else {
        return Err(invalid("payload must be a zoom"));
    };
    let SegmentAnchor::Derived { anchor } = &seg.anchor else {
        return Err(invalid("zoom cues must carry a source anchor"));
    };
    let Some(material) = ir.materials.get(&anchor.material_id) else {
        return Err(invalid("unknown material id"));
    };
    let [s0, s1] = anchor.source;
    if s1.0 <= s0.0 {
        return Err(invalid("source range must be non-empty"));
    }
    if s0.0 < 0 || s1.0 > material.duration_us.0 {
        return Err(invalid("source range out of bounds"));
    }
    if easing_in_us.0 < 0 || easing_out_us.0 < 0 {
        return Err(invalid("easing durations must be non-negative"));
    }
    if !scale.is_finite() || *scale <= 1.0 {
        return Err(invalid("scale must be greater than 1.0"));
    }
    Ok(())
}

/// Validates a full replacement batch for the subtitle track before mutating the IR.
pub(crate) fn validate_subtitles(ir: &ProjectIr, segments: &[Segment]) -> Result<(), IrError> {
    for seg in segments {
        let invalid = |reason: &'static str| IrError::InvalidSubtitle {
            segment_id: seg.id.clone(),
            reason,
        };
        let Payload::Subtitle { words, .. } = &seg.payload else {
            return Err(invalid("payload must be a subtitle"));
        };
        let SegmentAnchor::Derived { anchor } = &seg.anchor else {
            return Err(invalid("subtitle cues must carry a source anchor"));
        };
        let Some(material) = ir.materials.get(&anchor.material_id) else {
            return Err(invalid("unknown material id"));
        };
        let [s0, s1] = anchor.source;
        if s0.0 < 0 || s0.0 > s1.0 || s1.0 > material.duration_us.0 {
            return Err(invalid("subtitle source range out of bounds"));
        }
        for word in words {
            let [w0, w1] = word.source;
            if w0.0 < s0.0 || w0.0 > w1.0 || w1.0 > s1.0 {
                return Err(invalid("word span outside subtitle source range"));
            }
        }
    }
    Ok(())
}

/// Validates a Tier 2 annotation segment before it enters `TrackKind::Annotation`.
pub(crate) fn validate_annotation(ir: &ProjectIr, seg: &Segment) -> Result<(), IrError> {
    let invalid = |reason: &'static str| IrError::InvalidAnnotation {
        segment_id: seg.id.clone(),
        reason,
    };
    let Payload::Annotation {
        kind,
        rect,
        strength,
        ..
    } = &seg.payload
    else {
        return Err(invalid("payload must be an annotation"));
    };
    let SegmentAnchor::Derived { anchor } = &seg.anchor else {
        return Err(invalid("annotations must carry a source anchor"));
    };
    let Some(material) = ir.materials.get(&anchor.material_id) else {
        return Err(invalid("unknown material id"));
    };
    let [s0, s1] = anchor.source;
    if s0.0 < 0 || s0.0 >= s1.0 || s1.0 > material.duration_us.0 {
        return Err(invalid("annotation source range out of bounds"));
    }
    if !rect
        .iter()
        .all(|v| v.is_finite() && (0.0..=1.0).contains(v))
    {
        return Err(invalid("rect coordinates must be finite in 0.0..=1.0"));
    }
    if !strength.is_finite() || !(0.05..=1.0).contains(strength) {
        return Err(invalid("strength must be finite in 0.05..=1.0"));
    }
    match kind {
        AnnotationKind::Blur | AnnotationKind::Mosaic | AnnotationKind::Highlight => {
            if rect[2] <= 0.0 || rect[3] <= 0.0 {
                return Err(invalid("box annotation width and height must be positive"));
            }
            if rect[0] + rect[2] > 1.001 || rect[1] + rect[3] > 1.001 {
                return Err(invalid("box annotation extends outside frame"));
            }
        }
        AnnotationKind::Arrow => {
            if (rect[2] - rect[0]).hypot(rect[3] - rect[1]) <= 0.005 {
                return Err(invalid("arrow annotation length must be > 0.005"));
            }
        }
    }
    Ok(())
}
