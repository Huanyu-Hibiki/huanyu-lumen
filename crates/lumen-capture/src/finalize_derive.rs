//! Telemetry parsing and clamped `t_zoom` / `t_step` derivation for finalized
//! recordings (private helper module for [`crate::finalize`]).

use std::collections::HashMap;
use std::path::Path;

use lumen_ir::{
    AnchorKind, ClickEvent, FrameState, NormRect, Payload, ProbeResult, Segment, SegmentAnchor,
    SourceAnchor, TimeUs, ZoomOrigin, ZoomPlan, cluster_clicks, compute_semantic_zoom,
    derive_steps,
};
use serde_json::Value;

use crate::CaptureError;

fn parse_rect(val: Option<&Value>) -> Option<NormRect> {
    let arr = val?.as_array()?;
    if arr.len() != 4 {
        return None;
    }
    let (x, y, w, h) = (
        arr[0].as_f64()? as f32,
        arr[1].as_f64()? as f32,
        arr[2].as_f64()? as f32,
        arr[3].as_f64()? as f32,
    );
    (w > 0.0 && h > 0.0).then_some(NormRect { x, y, w, h })
}

pub(crate) fn load_clicks_and_windows(
    input_path: &Path,
    semantic_path: &Path,
) -> Result<(Vec<ClickEvent>, Vec<i64>), CaptureError> {
    let mut by_id: HashMap<String, (ProbeResult, Option<String>)> = HashMap::new();
    let mut by_time: HashMap<i64, (ProbeResult, Option<String>)> = HashMap::new();
    for line in std::fs::read_to_string(semantic_path)?.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let probe = ProbeResult {
            element_rect: parse_rect(v.get("element").and_then(|e| e.get("rect"))),
            container_rect: parse_rect(v.get("container").and_then(|c| c.get("rect"))),
            window_rect: parse_rect(v.get("window").and_then(|w| w.get("rect"))),
        };
        let name = v
            .get("element")
            .and_then(|e| e.get("name"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        if let Some(id) = v.get("click_id").and_then(Value::as_str) {
            by_id.insert(id.to_owned(), (probe, name.clone()));
        }
        if let Some(t) = v.get("t_us").and_then(Value::as_i64) {
            by_time.insert(t, (probe, name));
        }
    }

    let mut clicks = Vec::new();
    let mut windows = Vec::new();
    let mut click_idx = 0_usize;
    for line in std::fs::read_to_string(input_path)?.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        match v.get("kind").and_then(Value::as_str) {
            Some("window") => {
                if let Some(t) = v.get("t_us").and_then(Value::as_i64) {
                    windows.push(t);
                }
            }
            Some("down") => {
                let (Some(t), Some(u), Some(vv)) = (
                    v.get("t_us").and_then(Value::as_i64),
                    v.get("u").and_then(Value::as_f64),
                    v.get("v").and_then(Value::as_f64),
                ) else {
                    continue;
                };
                let id = v
                    .get("click_id")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("clk_{click_idx}"));
                click_idx += 1;
                let (probe, name) = by_id
                    .get(&id)
                    .or_else(|| by_time.get(&t))
                    .cloned()
                    .unwrap_or_default();
                clicks.push(
                    ClickEvent::new(&id, t, u as f32, vv as f32, name.as_deref()).with_probe(probe),
                );
            }
            _ => {}
        }
    }
    Ok((clicks, windows))
}

fn clamp_span(source: [TimeUs; 2], duration_us: i64) -> Option<[TimeUs; 2]> {
    let start = source[0].0.clamp(0, duration_us);
    let end = source[1].0.clamp(start, duration_us);
    (start < end).then_some([TimeUs(start), TimeUs(end)])
}

pub(crate) fn build_zoom_segments(
    clicks: &[ClickEvent],
    windows: &[i64],
    duration_us: i64,
) -> Vec<Segment> {
    let mut out = Vec::new();
    for cluster in cluster_clicks(clicks) {
        let first = &clicks[cluster[0]];
        let t = first.sample.source_us.0;
        let frame = FrameState {
            window_changed: windows.iter().any(|&wt| wt <= t && t - wt <= 300_000),
            frame_diff_ratio: 0.0,
        };
        if let ZoomPlan::Cue {
            rect,
            scale,
            source,
            easing_in_us,
            easing_out_us,
            ..
        } = compute_semantic_zoom(first.sample, "m_screen", &first.probe, &frame, &[])
            && let Some(clamped) = clamp_span(source, duration_us)
        {
            out.push(Segment {
                id: format!("z{}", out.len() + 1),
                anchor: SegmentAnchor::Derived {
                    anchor: SourceAnchor {
                        kind: AnchorKind::Source,
                        material_id: "m_screen".into(),
                        source: clamped,
                    },
                },
                payload: Payload::Zoom {
                    rect: [rect.x, rect.y, rect.w, rect.h],
                    scale,
                    easing_in_us,
                    easing_out_us,
                    origin: ZoomOrigin::SemanticAuto,
                },
            });
        }
    }
    out
}

pub(crate) fn build_step_segments(clicks: &[ClickEvent], duration_us: i64) -> Vec<Segment> {
    derive_steps("m_screen", clicks)
        .into_iter()
        .filter_map(|mut seg| {
            let SegmentAnchor::Derived { ref mut anchor } = seg.anchor else {
                return None;
            };
            anchor.source = clamp_span(anchor.source, duration_us)?;
            Some(seg)
        })
        .collect()
}
