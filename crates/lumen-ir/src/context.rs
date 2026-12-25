//! `query_context`: the read-only view agents and the review bar consume.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::fingerprint::Fingerprint;
use crate::model::{ProjectIr, SegmentAnchor, TrackKind};
use crate::projection::{project_source_to_timeline, timeline_duration};
use crate::time::TimeUs;

/// Options for [`crate::EditorSession::query_context`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ContextQuery {
    /// Keep only items whose projected timeline span intersects `[start, end]`,
    /// and telemetry summaries whose projected timeline timestamp lies in `[start, end]`.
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

/// One timestamped, redacted screen-vocabulary entry projected onto the timeline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenTermSummary {
    pub source_us: TimeUs,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeline_us: Option<TimeUs>,
    pub terms: Vec<String>,
}

/// One click event from `telemetry/input.jsonl`, optionally enriched with a
/// non-password semantic control name and projected onto the timeline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClickSummary {
    pub id: String,
    pub source_us: TimeUs,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeline_us: Option<TimeUs>,
    pub u: f32,
    pub v: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control_name: Option<String>,
}

/// Read-only snapshot returned by `query_context`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectContext {
    pub project_fingerprint: Fingerprint,
    pub context_fingerprint: Option<Fingerprint>,
    /// Total length of the `main_video` track on the timeline.
    pub timeline_duration_us: TimeUs,
    pub items: Vec<ContextItem>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub screen_terms: Vec<ScreenTermSummary>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clicks: Vec<ClickSummary>,
}

#[derive(Deserialize)]
struct RawSemanticLine {
    t_us: i64,
    #[serde(default)]
    click_id: Option<String>,
    #[serde(default)]
    is_password: Option<bool>,
    #[serde(default)]
    vocabulary: Option<Vec<String>>,
    #[serde(default)]
    element: Option<RawNamed>,
    #[serde(default)]
    container: Option<RawNamed>,
    #[serde(default)]
    window: Option<RawNamed>,
}

#[derive(Deserialize)]
struct RawNamed {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    is_password: Option<bool>,
}

#[derive(Deserialize)]
struct RawInputLine {
    t_us: i64,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    click_id: Option<String>,
    #[serde(default)]
    u: Option<f64>,
    #[serde(default)]
    v: Option<f64>,
    #[serde(default)]
    x: Option<f64>,
    #[serde(default)]
    y: Option<f64>,
    #[serde(default)]
    control_name: Option<String>,
    #[serde(default)]
    is_password: Option<bool>,
}

fn is_password_flagged(raw: &RawSemanticLine) -> bool {
    raw.is_password == Some(true)
        || raw
            .element
            .as_ref()
            .is_some_and(|e| e.is_password == Some(true))
        || raw
            .container
            .as_ref()
            .is_some_and(|c| c.is_password == Some(true))
        || raw
            .window
            .as_ref()
            .is_some_and(|w| w.is_password == Some(true))
}

fn push_term(set: &mut BTreeSet<String>, raw: &str) {
    let t = raw.trim();
    if t.chars().count() >= 2 {
        set.insert(t.to_owned());
    }
}

fn in_timeline_range(timeline_us: Option<TimeUs>, range: Option<[TimeUs; 2]>) -> bool {
    match range {
        None => true,
        Some([start, end]) => timeline_us.is_some_and(|t| t >= start && t <= end),
    }
}

/// Parses `telemetry/semantic.jsonl` and `telemetry/input.jsonl`, strictly
/// redacting any record flagged `is_password == true` (decision T2), projects
/// timestamps via `screen_material_id`, filters by `opts.timeline_range`, and
/// attaches the resulting summaries to `ctx`.
pub fn attach_telemetry(
    ctx: &mut ProjectContext,
    ir: &ProjectIr,
    opts: ContextQuery,
    screen_material_id: &str,
    semantic_jsonl: &[u8],
    input_jsonl: &[u8],
) {
    let screen_origin_us = ir
        .materials
        .get(screen_material_id)
        .map_or(0, |m| m.origin_us.0.max(0));
    let mut name_by_id: BTreeMap<String, String> = BTreeMap::new();
    let mut name_by_time: BTreeMap<i64, String> = BTreeMap::new();
    let mut id_by_time: BTreeMap<i64, String> = BTreeMap::new();
    let mut redacted_ids: BTreeSet<String> = BTreeSet::new();
    let mut redacted_times: BTreeSet<i64> = BTreeSet::new();
    let mut screen_terms = Vec::new();

    if let Ok(text) = std::str::from_utf8(semantic_jsonl) {
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(raw) = serde_json::from_str::<RawSemanticLine>(trimmed) else {
                continue;
            };
            if is_password_flagged(&raw) {
                if let Some(id) = raw
                    .click_id
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty())
                {
                    redacted_ids.insert(id);
                }
                redacted_times.insert(raw.t_us);
                continue;
            }

            let elem_name = raw
                .element
                .as_ref()
                .and_then(|e| e.name.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let click_id = raw
                .click_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            if let Some(ref id) = click_id {
                id_by_time.entry(raw.t_us).or_insert_with(|| id.clone());
                if let Some(ref name) = elem_name {
                    name_by_id.insert(id.clone(), name.clone());
                }
            }
            if let Some(ref name) = elem_name {
                name_by_time.insert(raw.t_us, name.clone());
            }

            let mut set = BTreeSet::new();
            for term in raw.vocabulary.into_iter().flatten() {
                push_term(&mut set, &term);
            }
            for named in [raw.element, raw.container, raw.window]
                .into_iter()
                .flatten()
            {
                if let Some(name) = named.name {
                    push_term(&mut set, &name);
                    for tok in
                        name.split(|c: char| c.is_whitespace() || matches!(c, '/' | ':' | '|'))
                    {
                        push_term(&mut set, tok);
                    }
                }
            }
            if !set.is_empty() {
                let source_us = TimeUs(raw.t_us.saturating_sub(screen_origin_us));
                let timeline_us = project_source_to_timeline(ir, screen_material_id, source_us);
                if in_timeline_range(timeline_us, opts.timeline_range) {
                    screen_terms.push(ScreenTermSummary {
                        source_us,
                        timeline_us,
                        terms: set.into_iter().collect(),
                    });
                }
            }
        }
    }

    let mut clicks = Vec::new();
    let mut click_idx = 0_usize;
    if let Ok(text) = std::str::from_utf8(input_jsonl) {
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(raw) = serde_json::from_str::<RawInputLine>(trimmed) else {
                continue;
            };
            if !matches!(raw.kind.as_deref(), Some("down") | Some("click")) {
                continue;
            }
            let (Some(u), Some(v)) = (raw.u.or(raw.x), raw.v.or(raw.y)) else {
                continue;
            };
            if !u.is_finite() || !v.is_finite() {
                continue;
            }
            let id = raw
                .id
                .or(raw.click_id)
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .or_else(|| id_by_time.get(&raw.t_us).cloned())
                .unwrap_or_else(|| format!("clk_{click_idx}"));
            click_idx += 1;

            let source_us = TimeUs(raw.t_us.saturating_sub(screen_origin_us));
            let timeline_us = project_source_to_timeline(ir, screen_material_id, source_us);
            if !in_timeline_range(timeline_us, opts.timeline_range) {
                continue;
            }
            let redacted = raw.is_password == Some(true)
                || redacted_ids.contains(&id)
                || redacted_times.contains(&raw.t_us);
            let control_name = if redacted {
                None
            } else {
                raw.control_name
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty())
                    .or_else(|| name_by_id.get(&id).cloned())
                    .or_else(|| name_by_time.get(&raw.t_us).cloned())
            };
            clicks.push(ClickSummary {
                id,
                source_us,
                timeline_us,
                u: (u as f32).clamp(0.0, 1.0),
                v: (v as f32).clamp(0.0, 1.0),
                control_name,
            });
        }
    }

    screen_terms.sort_by_key(|entry| entry.source_us.0);
    clicks.sort_by_key(|entry| entry.source_us.0);
    ctx.screen_terms = screen_terms;
    ctx.clicks = clicks;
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
        screen_terms: Vec::new(),
        clicks: Vec::new(),
    }
}
