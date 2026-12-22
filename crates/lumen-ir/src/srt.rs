//! SubRip (`.srt`) exporter projecting source-anchored subtitle cues onto
//! Timeline Time and clamping to `timeline_duration(ir)` using integer µs math.

use crate::model::{ProjectIr, SegmentAnchor, TrackKind};
use crate::payload::Payload;
use crate::projection::{project_source_to_timeline, timeline_duration};

/// Exports the active subtitle cues of `ir` in SubRip (`.srt`) format.
///
/// Each cue's source endpoints are projected via [`project_source_to_timeline`]
/// (skipping cues whose anchor was cut out) and clamped to `[0, timeline_duration]`.
pub fn export_srt(ir: &ProjectIr) -> String {
    let Some(track) = ir.track(TrackKind::Subtitle) else {
        return String::new();
    };
    let max_us = timeline_duration(ir).0.max(0);
    let mut cues: Vec<(i64, i64, &str)> = Vec::new();
    for seg in &track.segments {
        let (SegmentAnchor::Derived { anchor }, Payload::Subtitle { text, .. }) =
            (&seg.anchor, &seg.payload)
        else {
            continue;
        };
        let (Some(start_tl), Some(end_tl)) = (
            project_source_to_timeline(ir, &anchor.material_id, anchor.source[0]),
            project_source_to_timeline(ir, &anchor.material_id, anchor.source[1]),
        ) else {
            continue;
        };
        let start = start_tl.0.clamp(0, max_us);
        let end = end_tl.0.clamp(0, max_us);
        if end > start {
            cues.push((start, end, text.as_str()));
        }
    }
    cues.sort_by_key(|(s, e, _)| (*s, *e));

    let mut out = String::new();
    for (idx, (start, end, text)) in cues.into_iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        out.push_str(&format!(
            "{}\n{} --> {}\n{}\n",
            idx + 1,
            fmt_srt_time(start),
            fmt_srt_time(end),
            text
        ));
    }
    out
}

fn fmt_srt_time(us: i64) -> String {
    let ms_total = us.max(0) / 1_000;
    let ms = ms_total % 1_000;
    let s_total = ms_total / 1_000;
    let s = s_total % 60;
    let m_total = s_total / 60;
    let m = m_total % 60;
    let h = m_total / 60;
    format!("{h:02}:{m:02}:{s:02},{ms:03}")
}
