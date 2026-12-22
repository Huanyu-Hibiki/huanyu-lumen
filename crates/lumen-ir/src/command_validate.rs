use crate::error::IrError;
use crate::model::{ProjectIr, Segment, SegmentAnchor};
use crate::payload::Payload;

/// Structural checks for a zoom cue before it may enter the zoom track.
pub(crate) fn validate_zoom(seg: &Segment) -> Result<(), IrError> {
    let invalid = |reason: &'static str| IrError::InvalidZoom {
        segment_id: seg.id.clone(),
        reason,
    };
    let Payload::Zoom { scale, .. } = &seg.payload else {
        return Err(invalid("payload must be a zoom"));
    };
    let SegmentAnchor::Derived { anchor } = &seg.anchor else {
        return Err(invalid("zoom cues must carry a source anchor"));
    };
    if anchor.source[1].0 <= anchor.source[0].0 {
        return Err(invalid("source range must be non-empty"));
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
