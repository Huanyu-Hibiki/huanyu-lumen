//! Read-only timeline view projection built from the live `EditorSession` IR.

use lumen_ir::{EditorSession, project_source_to_timeline, timeline_duration};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct SegmentView {
    pub id: String,
    pub kind: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    pub timeline_x_us: i64,
    pub timeline_w_us: i64,
    pub speed: f64,
}

#[derive(Debug, Serialize)]
pub struct TrackView {
    pub id: String,
    pub kind: String,
    pub segments: Vec<SegmentView>,
}

#[derive(Debug, Serialize)]
pub struct TimelineState {
    pub ir: serde_json::Value,
    pub tracks: Vec<TrackView>,
    pub pauses: Vec<lumen_ir::TranscriptPause>,
    pub duration_us: i64,
    pub undo_depth: usize,
    pub can_redo: bool,
}

pub(crate) fn build_state(session: &EditorSession) -> TimelineState {
    let ir = session.ir();
    let ir_json = serde_json::to_value(ir).unwrap_or(serde_json::Value::Null);
    let tracks: Vec<TrackView> = ir
        .tracks
        .iter()
        .map(|track| {
            let mut cursor_us = 0_i64;
            let segments = track
                .segments
                .iter()
                .map(|seg| {
                    let (x, w, speed) = match &seg.anchor {
                        // Media tracks are tightly laid out in order — never
                        // re-derive via closed-interval source lookup (which
                        // collides at shared cut boundaries after reorder).
                        lumen_ir::SegmentAnchor::Media { source, speed, .. } => {
                            let dur = if speed.is_finite() && *speed > 0.0 {
                                (((source[1].0.saturating_sub(source[0].0).max(0)) as f64) / speed)
                                    .round()
                                    .clamp(0.0, i64::MAX as f64)
                                    as i64
                            } else {
                                0
                            };
                            let x0 = cursor_us;
                            cursor_us = cursor_us.saturating_add(dur);
                            (x0, dur, *speed)
                        }
                        lumen_ir::SegmentAnchor::Derived { anchor } => {
                            let (x0, w0) = match (
                                project_source_to_timeline(
                                    ir,
                                    &anchor.material_id,
                                    anchor.source[0],
                                ),
                                project_source_to_timeline(
                                    ir,
                                    &anchor.material_id,
                                    anchor.source[1],
                                ),
                            ) {
                                (Some(a), Some(b)) if b.0 > a.0 => (a.0, b.0 - a.0),
                                _ => (0, 0),
                            };
                            (x0, w0, 1.0_f64)
                        }
                    };
                    let (kind, label, origin) = match &seg.payload {
                        lumen_ir::Payload::Zoom { scale, origin, .. } => {
                            let origin_str = match origin {
                                lumen_ir::ZoomOrigin::SemanticAuto => "semantic_auto",
                                lumen_ir::ZoomOrigin::UserManual => "user_manual",
                            };
                            ("zoom", format!("{scale:.1}x"), Some(origin_str.into()))
                        }
                        lumen_ir::Payload::Subtitle { text, .. } => {
                            let preview: String = text.chars().take(18).collect();
                            ("subtitle", preview, None)
                        }
                        lumen_ir::Payload::Step { title, .. } => ("step", title.clone(), None),
                        lumen_ir::Payload::Annotation { kind, .. } => {
                            ("annotation", format!("{kind:?}").to_lowercase(), None)
                        }
                        _ => ("media", seg.id.clone(), None),
                    };
                    SegmentView {
                        id: seg.id.clone(),
                        kind: kind.into(),
                        label,
                        origin,
                        timeline_x_us: x,
                        timeline_w_us: w,
                        speed,
                    }
                })
                .collect();
            TrackView {
                id: track.id.clone(),
                kind: serde_json::to_value(track.kind)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .unwrap_or_default(),
                segments,
            }
        })
        .collect();
    TimelineState {
        ir: ir_json,
        tracks,
        pauses: lumen_ir::detect_transcript_pauses(ir, lumen_ir::DEFAULT_MIN_PAUSE_US),
        duration_us: timeline_duration(ir).0,
        undo_depth: session.undo_depth(),
        can_redo: session.can_redo(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_origin_is_projected_and_non_zoom_omits_origin() {
        let ir: lumen_ir::ProjectIr = serde_json::from_value(serde_json::json!({
            "schema_version": 2,
            "project_id": "timeline-view-origin-test",
            "canvas": {
                "width": 1920,
                "height": 1080,
                "fps": 60,
                "aspect": "16:9",
                "background": { "kind": "gradient", "angle_deg": 135, "stops": ["#131b2e", "#090d17"] },
                "padding_ratio": 0.06,
                "corner_radius_px": 16.0,
                "shadow_intensity": 0.35
            },
            "materials": {
                "m_screen": {
                    "kind": "screen_video",
                    "rel_path": "media/screen-000.mp4",
                    "width": 1920,
                    "height": 1080,
                    "duration_us": 10000000,
                    "origin_us": 0,
                    "has_cursor_baked": false
                }
            },
            "telemetry": { "input": "telemetry/input.jsonl", "semantic": "telemetry/semantic.jsonl" },
            "transcript": { "rel_path": "transcript/raw.json", "model": "none", "engine": "test" },
            "tracks": [
                {
                    "id": "t_main",
                    "kind": "main_video",
                    "segments": [{
                        "id": "s1",
                        "material_id": "m_screen",
                        "source": [0, 10000000],
                        "speed": 1.0,
                        "payload": { "type": "plain" }
                    }]
                },
                {
                    "id": "t_zoom",
                    "kind": "zoom",
                    "segments": [
                        {
                            "id": "z_auto",
                            "anchor": { "kind": "source", "material_id": "m_screen", "source": [1000000, 3000000] },
                            "payload": {
                                "type": "zoom",
                                "rect": [0.1, 0.1, 0.5, 0.5],
                                "scale": 1.8,
                                "easing_in_us": 300000,
                                "easing_out_us": 300000,
                                "origin": "semantic_auto"
                            }
                        },
                        {
                            "id": "z_manual",
                            "anchor": { "kind": "source", "material_id": "m_screen", "source": [4000000, 6000000] },
                            "payload": {
                                "type": "zoom",
                                "rect": [0.2, 0.2, 0.4, 0.4],
                                "scale": 2.2,
                                "easing_in_us": 300000,
                                "easing_out_us": 300000,
                                "origin": "user_manual"
                            }
                        }
                    ]
                },
                {
                    "id": "t_step",
                    "kind": "step",
                    "segments": [{
                        "id": "p1",
                        "anchor": { "kind": "source", "material_id": "m_screen", "source": [1000000, 2500000] },
                        "payload": { "type": "step", "title": "Intro", "click_ids": [] }
                    }]
                }
            ],
            "cursor": { "visible": true, "smoothing": 0.35, "size_scale": 1.0, "click_ripple": true },
            "markers": []
        }))
        .expect("valid test IR");

        let session = EditorSession::new(ir);
        let state = build_state(&session);

        let zoom_track = state
            .tracks
            .iter()
            .find(|t| t.kind == "zoom")
            .expect("zoom track");
        assert_eq!(
            zoom_track.segments[0].origin.as_deref(),
            Some("semantic_auto")
        );
        assert_eq!(
            zoom_track.segments[1].origin.as_deref(),
            Some("user_manual")
        );

        let step_track = state
            .tracks
            .iter()
            .find(|t| t.kind == "step")
            .expect("step track");
        assert_eq!(step_track.segments[0].origin, None);

        let json = serde_json::to_value(&step_track.segments[0]).expect("serialize step");
        assert!(json.get("origin").is_none());
    }
}
