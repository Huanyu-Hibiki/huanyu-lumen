use crate::calibrate::join_subtitle_words;
use crate::error::IrError;
use crate::model::{AnchorKind, ProjectIr, Segment, SegmentAnchor, SourceAnchor, TrackKind};
use crate::payload::{Payload, WordSpan};
use crate::time::TimeUs;

fn invalid(cue_id: &str, reason: &'static str) -> IrError {
    IrError::InvalidSubtitle {
        segment_id: cue_id.to_owned(),
        reason,
    }
}

fn clamp_words_monotonic(words: &mut [WordSpan], s0: i64, s1: i64) {
    let mut prev = s0;
    for w in words {
        let ws = w.source[0].0.clamp(prev, s1);
        let we = w.source[1].0.clamp(ws, s1);
        w.source = [TimeUs(ws), TimeUs(we)];
        prev = we;
    }
}

/// Trims a subtitle cue's Source Time span and proportionally remaps its word spans.
pub(crate) fn set_subtitle_range(
    ir: &mut ProjectIr,
    cue_id: &str,
    source: [TimeUs; 2],
) -> Result<(), IrError> {
    let [new_s0, new_s1] = [source[0].0, source[1].0];
    if new_s0 < 0 || new_s1 <= new_s0 {
        return Err(invalid(cue_id, "range must be non-empty and non-negative"));
    }
    let track = ir
        .track(TrackKind::Subtitle)
        .ok_or_else(|| IrError::UnknownSegment {
            segment_id: cue_id.to_owned(),
        })?;
    let seg = track
        .segments
        .iter()
        .find(|s| s.id == cue_id)
        .ok_or_else(|| IrError::UnknownSegment {
            segment_id: cue_id.to_owned(),
        })?;
    let (SegmentAnchor::Derived { anchor }, Payload::Subtitle { .. }) = (&seg.anchor, &seg.payload)
    else {
        return Err(invalid(
            cue_id,
            "segment must be a source-anchored subtitle",
        ));
    };
    let material = ir
        .materials
        .get(&anchor.material_id)
        .ok_or_else(|| invalid(cue_id, "unknown material id"))?;
    if new_s1 > material.duration_us.0 {
        return Err(invalid(cue_id, "range exceeds material duration"));
    }
    let old_s0 = anchor.source[0].0;
    let old_len = (anchor.source[1].0 - old_s0).max(1) as i128;
    let new_len = (new_s1 - new_s0) as i128;

    let seg_mut = ir
        .segment_mut(cue_id)
        .ok_or_else(|| IrError::UnknownSegment {
            segment_id: cue_id.to_owned(),
        })?;
    if let SegmentAnchor::Derived { anchor } = &mut seg_mut.anchor {
        anchor.source = source;
    }
    if let Payload::Subtitle { words, .. } = &mut seg_mut.payload {
        let mut prev = new_s0;
        for w in words.iter_mut() {
            let mapped_s = new_s0 + (((w.source[0].0 - old_s0) as i128 * new_len) / old_len) as i64;
            let mapped_e = new_s0 + (((w.source[1].0 - old_s0) as i128 * new_len) / old_len) as i64;
            let ws = mapped_s.clamp(prev, new_s1);
            let we = mapped_e.clamp(ws, new_s1);
            w.source = [TimeUs(ws), TimeUs(we)];
            prev = we;
        }
    }
    Ok(())
}

/// Splits a subtitle cue strictly inside its Source Time range into `{id}` and `{id}_r`.
pub(crate) fn split_subtitle(
    ir: &mut ProjectIr,
    cue_id: &str,
    split_source_us: TimeUs,
) -> Result<(), IrError> {
    let mut right_id = format!("{cue_id}_r");
    while ir.segment(&right_id).is_some() {
        right_id.push_str("_r");
    }
    let track = ir
        .track_mut(TrackKind::Subtitle)
        .ok_or_else(|| IrError::UnknownSegment {
            segment_id: cue_id.to_owned(),
        })?;
    let idx = track
        .segments
        .iter()
        .position(|s| s.id == cue_id)
        .ok_or_else(|| IrError::UnknownSegment {
            segment_id: cue_id.to_owned(),
        })?;
    let orig = track.segments[idx].clone();
    let (SegmentAnchor::Derived { anchor }, Payload::Subtitle { text, words }) =
        (&orig.anchor, &orig.payload)
    else {
        return Err(invalid(
            cue_id,
            "segment must be a source-anchored subtitle",
        ));
    };
    let [s0, s1] = [anchor.source[0].0, anchor.source[1].0];
    let split = split_source_us.0;
    if split <= s0 || split >= s1 {
        return Err(invalid(
            cue_id,
            "split point must lie strictly inside cue range",
        ));
    }

    let (mut left_words, mut right_words): (Vec<WordSpan>, Vec<WordSpan>) = words
        .iter()
        .cloned()
        .partition(|w| (w.source[0].0 + w.source[1].0) / 2 < split);
    clamp_words_monotonic(&mut left_words, s0, split);
    clamp_words_monotonic(&mut right_words, split, s1);

    let (left_text, right_text) = if !left_words.is_empty() || !right_words.is_empty() {
        (
            join_subtitle_words(&left_words),
            join_subtitle_words(&right_words),
        )
    } else {
        let chars: Vec<char> = text.chars().collect();
        let mid = chars.len() / 2;
        (chars[..mid].iter().collect(), chars[mid..].iter().collect())
    };

    let left = Segment {
        id: orig.id.clone(),
        anchor: SegmentAnchor::Derived {
            anchor: SourceAnchor {
                kind: AnchorKind::Source,
                material_id: anchor.material_id.clone(),
                source: [TimeUs(s0), TimeUs(split)],
            },
        },
        payload: Payload::Subtitle {
            text: left_text,
            words: left_words,
        },
    };
    let right = Segment {
        id: right_id,
        anchor: SegmentAnchor::Derived {
            anchor: SourceAnchor {
                kind: AnchorKind::Source,
                material_id: anchor.material_id.clone(),
                source: [TimeUs(split), TimeUs(s1)],
            },
        },
        payload: Payload::Subtitle {
            text: right_text,
            words: right_words,
        },
    };
    track.segments[idx] = left;
    track.segments.insert(idx + 1, right);
    Ok(())
}

/// Merges two subtitle cues on the same material into `first_cue_id`.
pub(crate) fn merge_subtitles(
    ir: &mut ProjectIr,
    first_cue_id: &str,
    second_cue_id: &str,
) -> Result<(), IrError> {
    if first_cue_id == second_cue_id {
        return Err(invalid(first_cue_id, "cannot merge a cue with itself"));
    }
    let track = ir
        .track_mut(TrackKind::Subtitle)
        .ok_or_else(|| IrError::UnknownSegment {
            segment_id: first_cue_id.to_owned(),
        })?;
    let idx_a = track
        .segments
        .iter()
        .position(|s| s.id == first_cue_id)
        .ok_or_else(|| IrError::UnknownSegment {
            segment_id: first_cue_id.to_owned(),
        })?;
    let idx_b = track
        .segments
        .iter()
        .position(|s| s.id == second_cue_id)
        .ok_or_else(|| IrError::UnknownSegment {
            segment_id: second_cue_id.to_owned(),
        })?;
    let (SegmentAnchor::Derived { anchor: a_anc }, Payload::Subtitle { words: a_words, .. }) = (
        &track.segments[idx_a].anchor,
        &track.segments[idx_a].payload,
    ) else {
        return Err(invalid(first_cue_id, "segment must be a subtitle"));
    };
    let (SegmentAnchor::Derived { anchor: b_anc }, Payload::Subtitle { words: b_words, .. }) = (
        &track.segments[idx_b].anchor,
        &track.segments[idx_b].payload,
    ) else {
        return Err(invalid(second_cue_id, "segment must be a subtitle"));
    };
    if a_anc.material_id != b_anc.material_id {
        return Err(invalid(
            second_cue_id,
            "cannot merge subtitles from different materials",
        ));
    }

    let s0 = a_anc.source[0].0.min(b_anc.source[0].0);
    let s1 = a_anc.source[1].0.max(b_anc.source[1].0);
    let mut combined_words = if a_anc.source[0] <= b_anc.source[0] {
        [a_words.as_slice(), b_words.as_slice()].concat()
    } else {
        [b_words.as_slice(), a_words.as_slice()].concat()
    };
    combined_words.sort_by_key(|w| w.source[0]);
    clamp_words_monotonic(&mut combined_words, s0, s1);

    let merged = Segment {
        id: first_cue_id.to_owned(),
        anchor: SegmentAnchor::Derived {
            anchor: SourceAnchor {
                kind: AnchorKind::Source,
                material_id: a_anc.material_id.clone(),
                source: [TimeUs(s0), TimeUs(s1)],
            },
        },
        payload: Payload::Subtitle {
            text: join_subtitle_words(&combined_words),
            words: combined_words,
        },
    };
    track.segments[idx_a] = merged;
    track.segments.remove(idx_b);
    Ok(())
}

/// Accepts (clears `corrected_from`) or reverts (restores original text) one calibration suggestion.
pub(crate) fn resolve_subtitle_correction(
    ir: &mut ProjectIr,
    cue_id: &str,
    word_index: usize,
    accept: bool,
) -> Result<(), IrError> {
    let seg = ir
        .segment_mut(cue_id)
        .ok_or_else(|| IrError::UnknownSegment {
            segment_id: cue_id.to_owned(),
        })?;
    let Payload::Subtitle { text, words } = &mut seg.payload else {
        return Err(invalid(cue_id, "segment must be a subtitle"));
    };
    let Some(word) = words.get_mut(word_index) else {
        return Err(invalid(cue_id, "word index out of bounds"));
    };
    let Some(orig) = word.corrected_from.take() else {
        return Err(invalid(cue_id, "word has no pending correction"));
    };
    if !accept {
        word.word = orig;
        *text = join_subtitle_words(words);
    }
    Ok(())
}
