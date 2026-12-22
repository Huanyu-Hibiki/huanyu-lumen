use serde::{Deserialize, Serialize};

use crate::error::IrError;
use crate::model::{ProjectIr, Segment, SegmentAnchor, TrackKind};
use crate::payload::Payload;
use crate::time::TimeUs;

/// How a transaction is allowed to land (architecture §5.3, decision I4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApplyPolicy {
    /// Applied at once. Only permitted for commands that touch neither timeline nor
    /// picture (subtitle text, step titles, markers).
    Immediate,
    /// Staged for review; applied only when accepted, as a single undo step.
    #[default]
    Proposal,
}

/// Supported v0.1 webcam layouts (decision P6).
pub const VALID_CAMERA_LAYOUTS: [&str; 4] = ["pip_auto_avoid", "pip_fixed", "fullscreen", "hidden"];

/// One atomic edit. Time fields are [`TimeUs`]; derived tracks never need rewriting
/// because they are source-anchored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Command {
    /// Splits the `main_video` segment containing `timeline_us` into two.
    SplitMainAt { timeline_us: TimeUs },
    /// Removes a segment from its track; the timeline ripples automatically.
    DeleteSegment { segment_id: String },
    /// Inserts or replaces a zoom cue by segment ID.
    UpsertZoom { segment: Segment },
    /// Replaces a subtitle cue's text. `expected_text` is a compare-and-swap guard.
    SetSubtitleText {
        cue_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_text: Option<String>,
        new_text: String,
    },
    /// Renames a step.
    SetStepTitle { step_id: String, new_title: String },
    /// Reorders a segment within its track (timeline drag): removes it and
    /// inserts it at `to_index` of the same track. Tight-layout model: the
    /// timeline position IS the segment order (projection.rs).
    MoveSegment { segment_id: String, to_index: usize },
    /// Sets the constant playback speed of a media segment. The timeline
    /// length re-projects as `(end - start) / speed` (projection.rs).
    SetSpeed { segment_id: String, speed: f64 },
    /// Switches the layout mode of a camera segment (one of [`VALID_CAMERA_LAYOUTS`]).
    SetCameraLayout { segment_id: String, layout: String },
    /// Replaces the entire subtitle track and updates `ir.transcript.{engine, model}`.
    ReplaceSubtitles {
        engine: String,
        model: String,
        segments: Vec<Segment>,
    },
    /// Trims a subtitle cue's Source Time span and remaps word spans proportionally.
    SetSubtitleRange { cue_id: String, source: [TimeUs; 2] },
    /// Splits a subtitle cue at `split_source_us` into `{cue_id}` and `{cue_id}_r`.
    SplitSubtitle {
        cue_id: String,
        split_source_us: TimeUs,
    },
    /// Merges two subtitle cues on the same material into `first_cue_id`.
    MergeSubtitles {
        first_cue_id: String,
        second_cue_id: String,
    },
    /// Accepts or reverts one L1 screen-vocabulary correction (`corrected_from`).
    ResolveSubtitleCorrection {
        cue_id: String,
        word_index: usize,
        accept: bool,
    },
}

impl Command {
    pub fn name(&self) -> &'static str {
        match self {
            Command::SplitMainAt { .. } => "split_main_at",
            Command::DeleteSegment { .. } => "delete_segment",
            Command::UpsertZoom { .. } => "upsert_zoom",
            Command::SetSubtitleText { .. } => "set_subtitle_text",
            Command::SetStepTitle { .. } => "set_step_title",
            Command::MoveSegment { .. } => "move_segment",
            Command::SetSpeed { .. } => "set_speed",
            Command::SetCameraLayout { .. } => "set_camera_layout",
            Command::ReplaceSubtitles { .. } => "replace_subtitles",
            Command::SetSubtitleRange { .. } => "set_subtitle_range",
            Command::SplitSubtitle { .. } => "split_subtitle",
            Command::MergeSubtitles { .. } => "merge_subtitles",
            Command::ResolveSubtitleCorrection { .. } => "resolve_subtitle_correction",
        }
    }

    /// Whether this command may be applied with [`ApplyPolicy::Immediate`].
    pub fn is_immediate_safe(&self) -> bool {
        matches!(
            self,
            Command::SetSubtitleText { .. }
                | Command::SetStepTitle { .. }
                | Command::ResolveSubtitleCorrection { .. }
        )
    }
}

/// An atomic edit batch submitted to the transaction core.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transaction {
    pub policy: ApplyPolicy,
    /// CAS guard on the project: must equal the current `project_fingerprint` when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_project: Option<crate::Fingerprint>,
    /// CAS guard on the read-only inputs: must equal the session's context fingerprint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_context: Option<crate::Fingerprint>,
    pub summary: String,
    pub commands: Vec<Command>,
}

/// Applies one command in place. Fails without leaving a partial edit of `ir`
/// (callers apply onto a scratch clone so a failed transaction never lands partially).
pub(crate) fn apply(ir: &mut ProjectIr, cmd: &Command) -> Result<(), IrError> {
    match cmd {
        Command::SetStepTitle { step_id, new_title } => {
            let seg = segment_or_unknown(ir, step_id)?;
            match &mut seg.payload {
                Payload::Step { title, .. } => *title = new_title.clone(),
                _ => {
                    return Err(IrError::WrongSegmentKind {
                        segment_id: step_id.clone(),
                        expected: "step",
                    });
                }
            }
            Ok(())
        }
        Command::SetSubtitleText {
            cue_id,
            expected_text,
            new_text,
        } => {
            let seg = segment_or_unknown(ir, cue_id)?;
            match &mut seg.payload {
                Payload::Subtitle { text, .. } => {
                    if let Some(expected) = expected_text {
                        if text != expected {
                            return Err(IrError::StaleText {
                                cue_id: cue_id.clone(),
                                expected: Some(expected.clone()),
                                actual: Some(text.clone()),
                            });
                        }
                    }
                    *text = new_text.clone();
                }
                _ => {
                    return Err(IrError::WrongSegmentKind {
                        segment_id: cue_id.clone(),
                        expected: "subtitle",
                    });
                }
            }
            Ok(())
        }
        Command::UpsertZoom { segment } => {
            crate::command_validate::validate_zoom(segment)?;
            let track = ir
                .track_mut(TrackKind::Zoom)
                .ok_or_else(|| IrError::UnknownSegment {
                    segment_id: segment.id.clone(),
                })?;
            match track.segments.iter_mut().find(|s| s.id == segment.id) {
                Some(existing) => *existing = segment.clone(),
                None => track.segments.push(segment.clone()),
            }
            Ok(())
        }
        Command::ReplaceSubtitles {
            engine,
            model,
            segments,
        } => {
            crate::command_validate::validate_subtitles(ir, segments)?;
            if let Some(track) = ir.track_mut(TrackKind::Subtitle) {
                track.segments = segments.clone();
            } else {
                ir.tracks.push(crate::model::Track {
                    id: "t_sub".into(),
                    kind: TrackKind::Subtitle,
                    segments: segments.clone(),
                });
            }
            ir.transcript.engine = engine.clone();
            ir.transcript.model = model.clone();
            Ok(())
        }
        Command::SetSubtitleRange { cue_id, source } => {
            crate::command_subtitles::set_subtitle_range(ir, cue_id, *source)
        }
        Command::SplitSubtitle {
            cue_id,
            split_source_us,
        } => crate::command_subtitles::split_subtitle(ir, cue_id, *split_source_us),
        Command::MergeSubtitles {
            first_cue_id,
            second_cue_id,
        } => crate::command_subtitles::merge_subtitles(ir, first_cue_id, second_cue_id),
        Command::ResolveSubtitleCorrection {
            cue_id,
            word_index,
            accept,
        } => {
            crate::command_subtitles::resolve_subtitle_correction(ir, cue_id, *word_index, *accept)
        }
        Command::SplitMainAt { timeline_us } => split_main_at(ir, *timeline_us),
        Command::MoveSegment {
            segment_id,
            to_index,
        } => move_segment(ir, segment_id, *to_index),
        Command::SetSpeed { segment_id, speed } => set_speed(ir, segment_id, *speed),
        Command::SetCameraLayout { segment_id, layout } => {
            set_camera_layout(ir, segment_id, layout)
        }
        Command::DeleteSegment { segment_id } => {
            let mut removed = false;
            for track in &mut ir.tracks {
                let before = track.segments.len();
                track.segments.retain(|s| s.id != *segment_id);
                removed |= track.segments.len() != before;
            }
            if removed {
                Ok(())
            } else {
                Err(IrError::UnknownSegment {
                    segment_id: segment_id.clone(),
                })
            }
        }
    }
}

/// Timeline drag (plan M1-3): reorders a segment within its own track.
/// The tight-layout model stores no absolute positions, so "move" IS the
/// segment order (projection.rs re-projects everything downstream).
fn move_segment(ir: &mut ProjectIr, segment_id: &str, to_index: usize) -> Result<(), IrError> {
    for track in &mut ir.tracks {
        let Some(pos) = track.segments.iter().position(|s| s.id == segment_id) else {
            continue;
        };
        // After removal the valid insertion range is 0..=len - 1; beyond that is
        // a caller bug and must fail, not clamp or panic.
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

/// Constant speed (plan M1-3): re-projects the segment timeline length as
/// `(end - start) / speed`. Media segments only — derived tracks are
/// source-anchored and follow automatically.
fn set_speed(ir: &mut ProjectIr, segment_id: &str, speed: f64) -> Result<(), IrError> {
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

fn set_camera_layout(ir: &mut ProjectIr, segment_id: &str, layout: &str) -> Result<(), IrError> {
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

fn segment_or_unknown<'a>(ir: &'a mut ProjectIr, id: &str) -> Result<&'a mut Segment, IrError> {
    ir.segment_mut(id).ok_or_else(|| IrError::UnknownSegment {
        segment_id: id.into(),
    })
}

/// Splits the `main_video` segment strictly containing `timeline_us`. The left half
/// keeps the segment ID; the right half gets a deterministic `{id}_r` so the same
/// transaction yields the same fingerprint on every machine.
fn split_main_at(ir: &mut ProjectIr, timeline_us: TimeUs) -> Result<(), IrError> {
    use crate::model::SegmentAnchor;
    let invalid = || IrError::InvalidSplitPoint { timeline_us };
    let track = ir.track(TrackKind::MainVideo).ok_or_else(invalid)?;

    // Phase 1 (read-only): locate the segment strictly containing `timeline_us`.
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

    // Phase 2: derive a project-unique, deterministic ID for the right half.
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

    // Phase 3 (write): replace with left, insert right.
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
