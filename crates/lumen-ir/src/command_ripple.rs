//! Linked multi-track ripple excision and transcript word-deletion editing (M2-3).

use std::collections::{HashMap, HashSet};

use crate::calibrate::join_subtitle_words;
pub use crate::command_steps::{DEFAULT_MIN_PAUSE_US, TranscriptPause, detect_transcript_pauses};
pub(crate) use crate::command_steps::{set_step_range, upsert_step};
use crate::error::IrError;
use crate::model::{AnchorKind, ProjectIr, Segment, SegmentAnchor, SourceAnchor, Track, TrackKind};
use crate::payload::{Payload, WordSpan};
use crate::projection::{project_source_to_timeline, segment_timeline_length, timeline_duration};
use crate::time::TimeUs;

fn unique_right_id(existing: &mut HashSet<String>, base: &str) -> String {
    let mut candidate = format!("{base}_r");
    while !existing.insert(candidate.clone()) {
        candidate.push_str("_r");
    }
    candidate
}

fn all_segment_ids(ir: &ProjectIr) -> HashSet<String> {
    ir.tracks
        .iter()
        .flat_map(|t| t.segments.iter().map(|s| s.id.clone()))
        .collect()
}

fn src_at(source: [TimeUs; 2], speed: f64, cursor: i64, tl: i64) -> TimeUs {
    let offset = (((tl - cursor).max(0) as f64) * speed).round() as i64;
    TimeUs(
        source[0]
            .0
            .saturating_add(offset)
            .clamp(source[0].0, source[1].0),
    )
}

fn excise_media_track(
    existing_ids: &mut HashSet<String>,
    track: &mut Track,
    r0: i64,
    r1: i64,
    excised_by_material: &mut HashMap<String, Vec<(i64, i64)>>,
) {
    let mut next_segments = Vec::with_capacity(track.segments.len() + 1);
    let mut cursor = 0_i64;
    for seg in track.segments.drain(..) {
        let SegmentAnchor::Media {
            material_id,
            source,
            speed,
        } = &seg.anchor
        else {
            next_segments.push(seg);
            continue;
        };
        let dur = segment_timeline_length(*source, *speed);
        let seg_end = cursor.saturating_add(dur);
        let ov0 = r0.max(cursor);
        let ov1 = r1.min(seg_end);
        if ov1 > ov0 {
            let es0 = src_at(*source, *speed, cursor, ov0).0;
            let es1 = src_at(*source, *speed, cursor, ov1).0;
            if es1 > es0 {
                excised_by_material
                    .entry(material_id.clone())
                    .or_default()
                    .push((es0, es1));
            }
        }
        let make_seg = |id: String, s0: TimeUs, s1: TimeUs| Segment {
            id,
            anchor: SegmentAnchor::Media {
                material_id: material_id.clone(),
                source: [s0, s1],
                speed: *speed,
            },
            payload: seg.payload.clone(),
        };
        if seg_end <= r0 || cursor >= r1 {
            next_segments.push(seg);
        } else if cursor >= r0 && seg_end <= r1 {
            // Fully covered by cut range: drop.
        } else if cursor < r0 && seg_end <= r1 {
            let cut = src_at(*source, *speed, cursor, r0);
            if cut > source[0] {
                next_segments.push(make_seg(seg.id, source[0], cut));
            }
        } else if cursor >= r0 && seg_end > r1 {
            let cut = src_at(*source, *speed, cursor, r1);
            if source[1] > cut {
                next_segments.push(make_seg(seg.id, cut, source[1]));
            }
        } else {
            let left_end = src_at(*source, *speed, cursor, r0);
            let right_start = src_at(*source, *speed, cursor, r1);
            if left_end > source[0] {
                next_segments.push(make_seg(seg.id.clone(), source[0], left_end));
            }
            if source[1] > right_start {
                let rid = unique_right_id(existing_ids, &seg.id);
                next_segments.push(make_seg(rid, right_start, source[1]));
            }
        }
        cursor = seg_end;
    }
    track.segments = next_segments;
}

fn is_media_kind(kind: TrackKind) -> bool {
    matches!(
        kind,
        TrackKind::MainVideo | TrackKind::Camera | TrackKind::Audio
    )
}

fn excise_all_media_tracks(
    ir: &mut ProjectIr,
    r0: i64,
    r1: i64,
) -> HashMap<String, Vec<(i64, i64)>> {
    let mut existing_ids = all_segment_ids(ir);
    let mut excised = HashMap::new();
    for track in &mut ir.tracks {
        if is_media_kind(track.kind) {
            excise_media_track(&mut existing_ids, track, r0, r1, &mut excised);
        }
    }
    excised
}

fn make_subtitle_seg(
    id: String,
    material_id: &str,
    source: [TimeUs; 2],
    words: Vec<WordSpan>,
) -> Segment {
    let text = join_subtitle_words(&words);
    Segment {
        id,
        anchor: SegmentAnchor::Derived {
            anchor: SourceAnchor {
                kind: AnchorKind::Source,
                material_id: material_id.to_owned(),
                source,
            },
        },
        payload: Payload::Subtitle { text, words },
    }
}

/// Cuts `timeline_range` from every media track in lockstep and prunes covered subtitle words.
pub(crate) fn ripple_delete_range(
    ir: &mut ProjectIr,
    timeline_range: [TimeUs; 2],
) -> Result<(), IrError> {
    let [r0, r1] = [timeline_range[0].0, timeline_range[1].0];
    let max_tl = timeline_duration(ir).0;
    if r0 < 0 || r1 <= r0 || r1 > max_tl {
        return Err(IrError::InvalidCutRange {
            range: timeline_range,
            reason: "cut range must satisfy 0 <= start < end <= timeline duration",
        });
    }
    let excised = excise_all_media_tracks(ir, r0, r1);
    let mut existing_ids = all_segment_ids(ir);
    let Some(sub_track) = ir.track_mut(TrackKind::Subtitle) else {
        return Ok(());
    };
    let mut next = Vec::with_capacity(sub_track.segments.len());
    for seg in sub_track.segments.drain(..) {
        let (SegmentAnchor::Derived { anchor }, Payload::Subtitle { words, .. }) =
            (&seg.anchor, &seg.payload)
        else {
            next.push(seg);
            continue;
        };
        let Some(cuts) = excised.get(&anchor.material_id) else {
            next.push(seg);
            continue;
        };
        if words.is_empty() {
            let covered = cuts
                .iter()
                .any(|&(cs, ce)| cs <= anchor.source[0].0 && ce >= anchor.source[1].0);
            if !covered {
                next.push(seg);
            }
            continue;
        }
        let mut runs: Vec<Vec<WordSpan>> = Vec::new();
        let mut current: Vec<WordSpan> = Vec::new();
        let mut dropped_any = false;
        for w in words {
            let mid = (w.source[0].0 + w.source[1].0) / 2;
            let in_cut = cuts.iter().any(|&(cs, ce)| mid > cs && mid < ce);
            if in_cut {
                dropped_any = true;
                if !current.is_empty() {
                    runs.push(std::mem::take(&mut current));
                }
            } else {
                current.push(w.clone());
            }
        }
        if !current.is_empty() {
            runs.push(current);
        }
        if !dropped_any {
            next.push(seg);
        } else {
            for (idx, run) in runs.into_iter().enumerate() {
                let s0 = run.first().unwrap().source[0];
                let s1 = run.last().unwrap().source[1];
                let id = if idx == 0 {
                    seg.id.clone()
                } else {
                    unique_right_id(&mut existing_ids, &seg.id)
                };
                next.push(make_subtitle_seg(id, &anchor.material_id, [s0, s1], run));
            }
        }
    }
    sub_track.segments = next;
    Ok(())
}

/// Deletes contiguous spoken words from `cue_id` and ripples all media tracks across that span.
pub(crate) fn delete_transcript_words(
    ir: &mut ProjectIr,
    cue_id: &str,
    word_indices: &[usize],
) -> Result<(), IrError> {
    let invalid = |reason: &'static str| IrError::InvalidSubtitle {
        segment_id: cue_id.to_owned(),
        reason,
    };
    if word_indices.is_empty() {
        return Err(invalid("word_indices must not be empty"));
    }
    let mut indices = word_indices.to_vec();
    indices.sort_unstable();
    indices.dedup();
    if !indices.windows(2).all(|w| w[1] == w[0] + 1) {
        return Err(invalid("selected word indices must be contiguous"));
    }

    let (mat_id, cue_source, words) = {
        let seg = ir.segment(cue_id).ok_or_else(|| IrError::UnknownSegment {
            segment_id: cue_id.to_owned(),
        })?;
        let (SegmentAnchor::Derived { anchor }, Payload::Subtitle { words, .. }) =
            (&seg.anchor, &seg.payload)
        else {
            return Err(invalid("segment must be a source-anchored subtitle"));
        };
        (anchor.material_id.clone(), anchor.source, words.clone())
    };
    let first = indices[0];
    let last = *indices.last().unwrap();
    if last >= words.len() {
        return Err(invalid("word index out of bounds"));
    }
    let cut_src_0 = words[first].source[0];
    let cut_src_1 = words[last].source[1];
    if cut_src_1 <= cut_src_0 {
        return Err(invalid("selected word span must be non-empty"));
    }
    let max_tl = timeline_duration(ir).0;
    let r0 = project_source_to_timeline(ir, &mat_id, cut_src_0)
        .ok_or_else(|| invalid("selected words are outside the timeline"))?
        .0
        .clamp(0, max_tl);
    let r1 = project_source_to_timeline(ir, &mat_id, cut_src_1)
        .ok_or_else(|| invalid("selected words are outside the timeline"))?
        .0
        .clamp(0, max_tl);
    if r1 <= r0 {
        return Err(invalid("projected word span must be non-empty"));
    }

    let left_words = words[..first].to_vec();
    let right_words = words[last + 1..].to_vec();
    excise_all_media_tracks(ir, r0, r1);
    let mut existing_ids = all_segment_ids(ir);
    let sub_track = ir
        .track_mut(TrackKind::Subtitle)
        .ok_or_else(|| IrError::UnknownSegment {
            segment_id: cue_id.to_owned(),
        })?;
    let idx = sub_track
        .segments
        .iter()
        .position(|s| s.id == cue_id)
        .ok_or_else(|| IrError::UnknownSegment {
            segment_id: cue_id.to_owned(),
        })?;
    match (left_words.is_empty(), right_words.is_empty()) {
        (true, true) => {
            sub_track.segments.remove(idx);
        }
        (false, true) => {
            sub_track.segments[idx] = make_subtitle_seg(
                cue_id.to_owned(),
                &mat_id,
                [cue_source[0], cut_src_0],
                left_words,
            );
        }
        (true, false) => {
            sub_track.segments[idx] = make_subtitle_seg(
                cue_id.to_owned(),
                &mat_id,
                [cut_src_1, cue_source[1]],
                right_words,
            );
        }
        (false, false) => {
            let rid = unique_right_id(&mut existing_ids, cue_id);
            sub_track.segments[idx] = make_subtitle_seg(
                cue_id.to_owned(),
                &mat_id,
                [cue_source[0], cut_src_0],
                left_words,
            );
            sub_track.segments.insert(
                idx + 1,
                make_subtitle_seg(rid, &mat_id, [cut_src_1, cue_source[1]], right_words),
            );
        }
    }
    Ok(())
}
