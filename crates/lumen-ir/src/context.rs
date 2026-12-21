//! `query_context`: the read-only view agents and the review bar consume.

use serde::{Deserialize, Serialize};

use crate::fingerprint::Fingerprint;
use crate::model::{ProjectIr, SegmentAnchor, TrackKind};
use crate::projection::{project_source_to_timeline, timeline_duration};
use crate::time::TimeUs;

/// Options for [`crate::EditorSession::query_context`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ContextQuery {
    /// Keep only items whose projected timeline span intersects `[start, end]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeline_range: Option<[TimeUs; 2]>,
}

/// One derived-track segment, projected onto the timeline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContextItem {
    pub track: TrackKind,
    pub segment_id: String,
    pub material_id: String,
    pub source: [TimeUs; 2],
    /// `None` when any part of the anchor was cut out of the timeline.
    pub timeline: Option<[TimeUs; 2]>,
    pub payload: crate::Payload,
}

/// Read-only snapshot returned by `query_context`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectContext {
    pub project_fingerprint: Fingerprint,
    pub context_fingerprint: Option<Fingerprint>,
    /// Total length of the `main_video` track on the timeline.
    pub timeline_duration_us: TimeUs,
    pub items: Vec<ContextItem>,
}

/// Tracks whose segments are source-anchored and therefore worth projecting for agents.
fn is_derived(kind: TrackKind) -> bool {
    matches!(
        kind,
        TrackKind::Zoom | TrackKind::Subtitle | TrackKind::Step | TrackKind::Annotation
    )
}

/// Both ends of `source` must still exist on the timeline, in order.
fn projected_span(ir: &ProjectIr, material_id: &str, source: [TimeUs; 2]) -> Option<[TimeUs; 2]> {
    let start = project_source_to_timeline(ir, material_id, source[0])?;
    let end = project_source_to_timeline(ir, material_id, source[1])?;
    (end >= start).then_some([start, end])
}

pub(crate) fn build(
    ir: &ProjectIr,
    context_fingerprint: Option<Fingerprint>,
    opts: ContextQuery,
) -> ProjectContext {
    let mut items = Vec::new();
    for track in ir.tracks.iter().filter(|t| is_derived(t.kind)) {
        for seg in &track.segments {
            let SegmentAnchor::Derived { anchor } = &seg.anchor else {
                continue;
            };
            let timeline = projected_span(ir, &anchor.material_id, anchor.source);
            if let Some([range_start, range_end]) = opts.timeline_range {
                let Some([item_start, item_end]) = timeline else {
                    continue;
                };
                if item_start > range_end || item_end < range_start {
                    continue;
                }
            }
            items.push(ContextItem {
                track: track.kind,
                segment_id: seg.id.clone(),
                material_id: anchor.material_id.clone(),
                source: anchor.source,
                timeline,
                payload: seg.payload.clone(),
            });
        }
    }
    ProjectContext {
        project_fingerprint: ir.project_fingerprint(),
        context_fingerprint,
        timeline_duration_us: timeline_duration(ir),
        items,
    }
}
