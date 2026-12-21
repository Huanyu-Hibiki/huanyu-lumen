use crate::model::{ProjectIr, SegmentAnchor, Track, TrackKind};
use crate::time::TimeUs;

/// Tracks whose segments own media and therefore lay out the timeline.
fn media_tracks(ir: &ProjectIr) -> impl Iterator<Item = &Track> {
    ir.tracks.iter().filter(|t| {
        matches!(
            t.kind,
            TrackKind::MainVideo | TrackKind::Camera | TrackKind::Audio
        )
    })
}

/// Total timeline length of the `main_video` track (zero when there is none).
pub fn timeline_duration(ir: &ProjectIr) -> TimeUs {
    TimeUs(
        media_tracks(ir)
            .filter(|t| t.kind == TrackKind::MainVideo)
            .flat_map(|t| t.segments.iter())
            .filter_map(|seg| match &seg.anchor {
                SegmentAnchor::Media { source, speed, .. } => {
                    Some(segment_timeline_length(*source, *speed))
                }
                SegmentAnchor::Derived { .. } => None,
            })
            .sum(),
    )
}

/// Timeline length of a media range: `(end - start) / speed`, rounded to whole microseconds.
pub(crate) fn segment_timeline_length(source: [TimeUs; 2], speed: f64) -> i64 {
    ((source[1].0 - source[0].0) as f64 / speed).round() as i64
}

/// Projects a Source Time coordinate on `material_id` to its Timeline Time.
/// `None` when that source instant was cut out of the timeline.
///
/// Each media track is laid out tightly from timeline zero, so the result is the sum of
/// the timeline lengths of every segment before the hit on that track, plus the
/// speed-scaled offset inside the hit segment.
pub fn project_source_to_timeline(
    ir: &ProjectIr,
    material_id: &str,
    source_us: TimeUs,
) -> Option<TimeUs> {
    for track in media_tracks(ir) {
        let mut cursor_us = 0_i64;
        for seg in &track.segments {
            let SegmentAnchor::Media {
                material_id: seg_material,
                source,
                speed,
            } = &seg.anchor
            else {
                continue;
            };
            if seg_material == material_id
                && source_us.0 >= source[0].0
                && source_us.0 <= source[1].0
            {
                let offset = ((source_us.0 - source[0].0) as f64 / speed).round() as i64;
                return Some(TimeUs(cursor_us + offset));
            }
            cursor_us += segment_timeline_length(*source, *speed);
        }
    }
    None
}

/// Projects a Timeline Time back to Source Time on `material_id`.
/// `None` when `timeline_us` falls outside that material's extent on the timeline.
///
/// Segments are half-open `[start, end)` except the last one on a track, which is
/// closed, so a boundary resolves to the segment that *begins* there.
pub fn project_timeline_to_source(
    ir: &ProjectIr,
    material_id: &str,
    timeline_us: TimeUs,
) -> Option<TimeUs> {
    if timeline_us.0 < 0 {
        return None;
    }
    let t = timeline_us.0;
    for track in media_tracks(ir) {
        let last_idx = track.segments.len().checked_sub(1);
        let mut cursor_us = 0_i64;
        for (idx, seg) in track.segments.iter().enumerate() {
            let SegmentAnchor::Media {
                material_id: seg_material,
                source,
                speed,
            } = &seg.anchor
            else {
                continue;
            };
            let dur = segment_timeline_length(*source, *speed);
            let inside = if Some(idx) == last_idx {
                t >= cursor_us && t <= cursor_us + dur
            } else {
                t >= cursor_us && t < cursor_us + dur
            };
            if inside && seg_material == material_id {
                let offset = ((t - cursor_us) as f64 * speed).round() as i64;
                return Some(TimeUs(
                    (source[0].0 + offset).clamp(source[0].0, source[1].0),
                ));
            }
            cursor_us += dur;
        }
    }
    None
}
