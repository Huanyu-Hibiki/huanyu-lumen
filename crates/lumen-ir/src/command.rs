use serde::{Deserialize, Serialize};

pub(crate) use crate::command_media::is_valid_speed;
use crate::command_media::{
    move_segment, segment_or_unknown, set_camera_cutout, set_camera_layout, set_canvas_layout,
    set_speed, split_main_at,
};
use crate::error::IrError;
use crate::model::{FramingMode, ProjectIr, Segment, TrackKind};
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

/// Supported webcam layouts (v0.1 layouts plus v0.2 portrait `"split_top"`).
pub const VALID_CAMERA_LAYOUTS: [&str; 5] = [
    "pip_auto_avoid",
    "pip_fixed",
    "fullscreen",
    "hidden",
    "split_top",
];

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
    /// Enables or disables AI portrait cutout on a camera segment.
    SetCameraCutout { segment_id: String, cutout: bool },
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
    /// Cuts `timeline_range` from every media track in lockstep and prunes covered subtitle words.
    RippleDeleteRange { timeline_range: [TimeUs; 2] },
    /// Deletes contiguous words from a subtitle cue and ripples every media track across that span.
    DeleteTranscriptWords {
        cue_id: String,
        word_indices: Vec<usize>,
    },
    /// Inserts or replaces a `step` segment on `TrackKind::Step`.
    UpsertStep { segment: Segment },
    /// Updates a `step` segment's Source Time span.
    SetStepRange {
        step_id: String,
        source: [TimeUs; 2],
    },
    /// Inserts or replaces an annotation segment on `TrackKind::Annotation`.
    UpsertAnnotation { segment: Segment },
    /// Switches the canvas aspect preset and optional framing mode.
    SetCanvasLayout {
        aspect: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        framing_mode: Option<FramingMode>,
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
            Command::SetCameraCutout { .. } => "set_camera_cutout",
            Command::ReplaceSubtitles { .. } => "replace_subtitles",
            Command::SetSubtitleRange { .. } => "set_subtitle_range",
            Command::SplitSubtitle { .. } => "split_subtitle",
            Command::MergeSubtitles { .. } => "merge_subtitles",
            Command::ResolveSubtitleCorrection { .. } => "resolve_subtitle_correction",
            Command::RippleDeleteRange { .. } => "ripple_delete_range",
            Command::DeleteTranscriptWords { .. } => "delete_transcript_words",
            Command::UpsertStep { .. } => "upsert_step",
            Command::SetStepRange { .. } => "set_step_range",
            Command::UpsertAnnotation { .. } => "upsert_annotation",
            Command::SetCanvasLayout { .. } => "set_canvas_layout",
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
                Payload::Subtitle { text, words } => {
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
                    if !words.is_empty() && crate::calibrate::join_subtitle_words(words) != *text {
                        words.clear();
                    }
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
            crate::command_validate::validate_zoom(ir, segment)?;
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
        Command::SetCameraCutout { segment_id, cutout } => {
            set_camera_cutout(ir, segment_id, *cutout)
        }
        Command::SetCanvasLayout {
            aspect,
            framing_mode,
        } => set_canvas_layout(ir, aspect, *framing_mode),
        Command::RippleDeleteRange { timeline_range } => {
            crate::command_ripple::ripple_delete_range(ir, *timeline_range)
        }
        Command::DeleteTranscriptWords {
            cue_id,
            word_indices,
        } => crate::command_ripple::delete_transcript_words(ir, cue_id, word_indices),
        Command::UpsertStep { segment } => crate::command_ripple::upsert_step(ir, segment),
        Command::SetStepRange { step_id, source } => {
            crate::command_ripple::set_step_range(ir, step_id, *source)
        }
        Command::UpsertAnnotation { segment } => {
            crate::command_validate::validate_annotation(ir, segment)?;
            if let Some(track) = ir.track_mut(TrackKind::Annotation) {
                match track.segments.iter_mut().find(|s| s.id == segment.id) {
                    Some(existing) => *existing = segment.clone(),
                    None => track.segments.push(segment.clone()),
                }
            } else {
                ir.tracks.push(crate::model::Track {
                    id: "t_ann".into(),
                    kind: TrackKind::Annotation,
                    segments: vec![segment.clone()],
                });
            }
            Ok(())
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
