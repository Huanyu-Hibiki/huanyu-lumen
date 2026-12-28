//! Media-track editing commands extracted from [`crate::command`] to stay under 400 lines.

use crate::command::VALID_CAMERA_LAYOUTS;
use crate::error::IrError;
use crate::model::{
    FramingMode, ProjectIr, Segment, SegmentAnchor, TrackKind, VALID_CANVAS_ASPECTS,
    canonical_canvas_dimensions,
};
use crate::payload::Payload;
use crate::time::TimeUs;

pub(crate) fn move_segment(
    ir: &mut ProjectIr,
    segment_id: &str,
    to_index: usize,
) -> Result<(), IrError> {
    for track in &mut ir.tracks {
        let Some(pos) = track.segments.iter().position(|s| s.id == segment_id) else {
            continue;
        };
        if to_index >= track.segments.len() {
            return Err(IrError::InvalidMoveIndex {
                segment_id: segment_id.into(),
                to_index,
            });
        }
        let seg = track.segments.remove(pos);
        track.segments.insert(to_index, seg);
        return Ok(());
    }
    Err(IrError::UnknownSegment {
        segment_id: segment_id.into(),
    })
}

pub(crate) fn is_valid_speed(speed: f64) -> bool {
    speed.is_finite() && (0.1..=16.0).contains(&speed)
}

pub(crate) fn set_speed(ir: &mut ProjectIr, segment_id: &str, speed: f64) -> Result<(), IrError> {
    if !is_valid_speed(speed) {
        return Err(IrError::InvalidSpeed {
            segment_id: segment_id.into(),
            speed,
        });
    }
    let seg = segment_or_unknown(ir, segment_id)?;
    match &mut seg.anchor {
        SegmentAnchor::Media {
            speed: existing, ..
        } => *existing = speed,
        SegmentAnchor::Derived { .. } => {
            return Err(IrError::WrongSegmentKind {
                segment_id: segment_id.into(),
                expected: "media",
            });
        }
    }
    Ok(())
}

pub(crate) fn set_camera_layout(
    ir: &mut ProjectIr,
    segment_id: &str,
    layout: &str,
) -> Result<(), IrError> {
    if !VALID_CAMERA_LAYOUTS.contains(&layout) {
        return Err(IrError::InvalidCameraLayout {
            segment_id: segment_id.into(),
            layout: layout.into(),
        });
    }
    let seg = segment_or_unknown(ir, segment_id)?;
    match &mut seg.payload {
        Payload::Camera {
            layout: existing, ..
        } => {
            *existing = layout.into();
            Ok(())
        }
        _ => Err(IrError::WrongSegmentKind {
            segment_id: segment_id.into(),
            expected: "camera",
        }),
    }
}

pub(crate) fn set_camera_cutout(
    ir: &mut ProjectIr,
    segment_id: &str,
    cutout: bool,
) -> Result<(), IrError> {
    let seg = segment_or_unknown(ir, segment_id)?;
    match &mut seg.payload {
        Payload::Camera {
            cutout: existing, ..
        } => {
            *existing = cutout;
            Ok(())
        }
        _ => Err(IrError::WrongSegmentKind {
            segment_id: segment_id.into(),
            expected: "camera",
        }),
    }
}

pub(crate) fn set_canvas_layout(
    ir: &mut ProjectIr,
    aspect: &str,
    framing_mode: Option<FramingMode>,
) -> Result<(), IrError> {
    if !VALID_CANVAS_ASPECTS.contains(&aspect) {
        return Err(IrError::InvalidCanvasAspect {
            aspect: aspect.into(),
        });
    }
    let (width, height) =
        canonical_canvas_dimensions(aspect).ok_or_else(|| IrError::InvalidCanvasAspect {
            aspect: aspect.into(),
        })?;
    ir.canvas.aspect = aspect.into();
    ir.canvas.width = width;
    ir.canvas.height = height;
    ir.canvas.framing_mode =
        Some(framing_mode.unwrap_or_else(|| FramingMode::default_for_aspect(aspect)));
    Ok(())
}

pub(crate) fn segment_or_unknown<'a>(
    ir: &'a mut ProjectIr,
    id: &str,
) -> Result<&'a mut Segment, IrError> {
    ir.segment_mut(id).ok_or_else(|| IrError::UnknownSegment {
        segment_id: id.into(),
    })
}

/// Splits the `main_video` segment strictly containing `timeline_us`.
pub(crate) fn split_main_at(ir: &mut ProjectIr, timeline_us: TimeUs) -> Result<(), IrError> {
    let invalid = || IrError::InvalidSplitPoint { timeline_us };
    let track = ir.track(TrackKind::MainVideo).ok_or_else(invalid)?;

    let mut cursor_us = 0_i64;
    let mut hit = None;
    for (idx, seg) in track.segments.iter().enumerate() {
        let SegmentAnchor::Media { source, speed, .. } = &seg.anchor else {
            continue;
        };
        let dur = crate::projection::segment_timeline_length(*source, *speed);
        if timeline_us.0 > cursor_us && timeline_us.0 < cursor_us + dur {
            let offset_src = ((timeline_us.0 - cursor_us) as f64 * speed).round() as i64;
            let split_src = TimeUs(source[0].0 + offset_src);
            if split_src.0 > source[0].0 && split_src.0 < source[1].0 {
                hit = Some((idx, split_src));
            }
            break;
        }
        cursor_us += dur;
    }
    let (idx, split_src) = hit.ok_or_else(invalid)?;

    let orig = track.segments[idx].clone();
    let SegmentAnchor::Media {
        material_id,
        source,
        speed,
    } = orig.anchor
    else {
        return Err(invalid());
    };
    let mut right_id = format!("{}_r", orig.id);
    while ir.segment(&right_id).is_some() {
        right_id.push_str("_r");
    }

    let left = Segment {
        id: orig.id.clone(),
        anchor: SegmentAnchor::Media {
            material_id: material_id.clone(),
            source: [source[0], split_src],
            speed,
        },
        payload: orig.payload.clone(),
    };
    let right = Segment {
        id: right_id,
        anchor: SegmentAnchor::Media {
            material_id,
            source: [split_src, source[1]],
            speed,
        },
        payload: orig.payload.clone(),
    };
    let track = ir.track_mut(TrackKind::MainVideo).ok_or_else(invalid)?;
    track.segments[idx] = left;
    track.segments.insert(idx + 1, right);
    Ok(())
}
