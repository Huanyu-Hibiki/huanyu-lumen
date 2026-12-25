//! Telemetry parsing and clamped `t_zoom` / `t_step` derivation for finalized
//! recordings (private helper module for [`crate::finalize`]).

use std::collections::BTreeMap;
use std::path::Path;

use lumen_ir::{
    AnchorKind, Background, BackgroundKind, Canvas, ClickEvent, CursorStyle, FrameState, Material,
    MaterialKind, NormRect, Payload, ProbeResult, ProjectIr, SCHEMA_VERSION, Segment,
    SegmentAnchor, SourceAnchor, Telemetry, TimeUs, Track, TrackKind, Transcript, ZoomOrigin,
    ZoomPlan, cluster_clicks, compute_semantic_zoom, derive_steps,
};
use serde_json::Value;

use crate::CaptureError;
use crate::finalize::FinalizeInput;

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
    screen_origin_us: i64,
) -> Result<(Vec<ClickEvent>, Vec<i64>), CaptureError> {
    let origin = screen_origin_us.max(0);
    let mut by_id: BTreeMap<String, (ProbeResult, Option<String>)> = BTreeMap::new();
    let mut by_time: BTreeMap<i64, (ProbeResult, Option<String>)> = BTreeMap::new();
    for line in std::fs::read_to_string(semantic_path)?.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if v.get("trigger").and_then(Value::as_str) == Some("ocr_idle") {
            continue;
        }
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
                    windows.push((t - origin).max(0));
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
                let src_t = (t - origin).max(0);
                clicks.push(
                    ClickEvent::new(&id, src_t, u as f32, vv as f32, name.as_deref())
                        .with_probe(probe),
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

pub(crate) fn build_project_ir(
    input: &FinalizeInput,
    screen_rel: &str,
    input_rel: &str,
    semantic_rel: &str,
    duration_us: i64,
    zoom_segs: Vec<Segment>,
    step_segs: Vec<Segment>,
) -> ProjectIr {
    let mut materials = BTreeMap::new();
    materials.insert(
        "m_screen".to_owned(),
        Material {
            kind: MaterialKind::ScreenVideo,
            rel_path: screen_rel.to_owned(),
            width: Some(input.width),
            height: Some(input.height),
            sample_rate: None,
            channels: None,
            duration_us: TimeUs(duration_us),
            origin_us: TimeUs(input.screen_origin_us.max(0)),
            has_cursor_baked: Some(false),
        },
    );
    let mut tracks = vec![Track {
        id: "t_main".into(),
        kind: TrackKind::MainVideo,
        segments: vec![Segment {
            id: "s1".into(),
            anchor: SegmentAnchor::Media {
                material_id: "m_screen".into(),
                source: [TimeUs(0), TimeUs(duration_us)],
                speed: 1.0,
            },
            payload: Payload::Plain,
        }],
    }];
    if let Some(cam) = &input.camera {
        materials.insert(
            "m_camera".to_owned(),
            Material {
                kind: MaterialKind::CameraVideo,
                rel_path: cam.rel_path.clone(),
                width: Some(cam.width),
                height: Some(cam.height),
                sample_rate: None,
                channels: None,
                duration_us: TimeUs(cam.duration_us.max(0)),
                origin_us: TimeUs(cam.origin_us.max(0)),
                has_cursor_baked: None,
            },
        );
        tracks.push(Track {
            id: "t_camera".into(),
            kind: TrackKind::Camera,
            segments: vec![Segment {
                id: "c1".into(),
                anchor: SegmentAnchor::Media {
                    material_id: "m_camera".into(),
                    source: [TimeUs(0), TimeUs(cam.duration_us.max(0))],
                    speed: 1.0,
                },
                payload: Payload::Camera {
                    layout: "pip_auto_avoid".into(),
                    shape: "rounded".into(),
                    mirror: false,
                    size: 0.20,
                    margin: 0.03,
                    cutout: false,
                },
            }],
        });
    }
    let audio_entries = [
        (
            "m_mic",
            "t_audio_mic",
            "a1",
            MaterialKind::MicAudio,
            &input.mic,
        ),
        (
            "m_system",
            "t_audio_system",
            "a2",
            MaterialKind::SystemAudio,
            &input.system_audio,
        ),
    ];
    for (mat_id, track_id, seg_id, kind, opt) in audio_entries {
        if let Some(audio) = opt {
            materials.insert(
                mat_id.to_owned(),
                Material {
                    kind,
                    rel_path: audio.rel_path.clone(),
                    width: None,
                    height: None,
                    sample_rate: Some(audio.sample_rate),
                    channels: Some(audio.channels),
                    duration_us: TimeUs(audio.duration_us.max(0)),
                    origin_us: TimeUs(audio.origin_us.max(0)),
                    has_cursor_baked: None,
                },
            );
            tracks.push(Track {
                id: track_id.into(),
                kind: TrackKind::Audio,
                segments: vec![Segment {
                    id: seg_id.into(),
                    anchor: SegmentAnchor::Media {
                        material_id: mat_id.into(),
                        source: [TimeUs(0), TimeUs(audio.duration_us.max(0))],
                        speed: 1.0,
                    },
                    payload: Payload::Audio {
                        gain_db: 0.0,
                        muted: false,
                    },
                }],
            });
        }
    }
    tracks.push(Track {
        id: "t_zoom".into(),
        kind: TrackKind::Zoom,
        segments: zoom_segs,
    });
    tracks.push(Track {
        id: "t_sub".into(),
        kind: TrackKind::Subtitle,
        segments: Vec::new(),
    });
    tracks.push(Track {
        id: "t_step".into(),
        kind: TrackKind::Step,
        segments: step_segs,
    });
    ProjectIr {
        schema_version: SCHEMA_VERSION,
        project_id: input.project_id.clone(),
        canvas: Canvas {
            width: input.width,
            height: input.height,
            fps: input.fps.max(1),
            aspect: "16:9".into(),
            background: Background {
                kind: BackgroundKind::Gradient,
                angle_deg: 135,
                stops: vec!["#131b2e".into(), "#090d17".into()],
            },
            padding_ratio: 0.06,
            corner_radius_px: 16.0,
            shadow_intensity: 0.35,
            framing_mode: None,
        },
        materials,
        telemetry: Telemetry {
            input: input_rel.into(),
            semantic: semantic_rel.into(),
        },
        transcript: Transcript {
            rel_path: "transcript/raw.json".into(),
            model: "none".into(),
            engine: "none".into(),
        },
        tracks,
        cursor: CursorStyle {
            visible: true,
            smoothing: 0.35,
            size_scale: 1.15,
            click_ripple: true,
        },
        markers: Vec::new(),
    }
}
