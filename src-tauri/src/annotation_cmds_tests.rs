use super::*;
use lumen_ir::{
    Background, BackgroundKind, Canvas, CursorStyle, Material, ProjectIr, SCHEMA_VERSION, Segment,
    SegmentAnchor, Telemetry, TimeUs, Track, Transcript,
};
use std::collections::BTreeMap;

fn ir_with_screen(duration_us: i64, with_screen: bool) -> ProjectIr {
    let mut materials = BTreeMap::new();
    let mut tracks = Vec::new();
    if with_screen {
        materials.insert(
            "m_screen".into(),
            Material {
                kind: MaterialKind::ScreenVideo,
                rel_path: "media/screen-000.mp4".into(),
                duration_us: TimeUs(duration_us),
                origin_us: TimeUs(0),
                width: Some(1920),
                height: Some(1080),
                sample_rate: None,
                channels: None,
                has_cursor_baked: Some(false),
            },
        );
        tracks.push(Track {
            id: "t_main".into(),
            kind: TrackKind::MainVideo,
            segments: vec![Segment {
                id: "seg_0".into(),
                anchor: SegmentAnchor::Media {
                    material_id: "m_screen".into(),
                    source: [TimeUs(0), TimeUs(duration_us)],
                    speed: 1.0,
                },
                payload: Payload::Plain,
            }],
        });
    }
    ProjectIr {
        schema_version: SCHEMA_VERSION,
        project_id: "ann-test".into(),
        canvas: Canvas {
            width: 1920,
            height: 1080,
            fps: 60,
            aspect: "16:9".into(),
            background: Background {
                kind: BackgroundKind::Gradient,
                angle_deg: 135,
                stops: vec!["#000000".into(), "#111111".into()],
            },
            padding_ratio: 0.0,
            corner_radius_px: 0.0,
            shadow_intensity: 0.0,
            framing_mode: None,
        },
        materials,
        tracks,
        telemetry: Telemetry {
            input: "telemetry/input.jsonl".into(),
            semantic: "telemetry/semantic.jsonl".into(),
        },
        transcript: Transcript {
            rel_path: "transcript/raw.json".into(),
            engine: String::new(),
            model: String::new(),
        },
        cursor: CursorStyle {
            visible: true,
            smoothing: 0.5,
            size_scale: 1.0,
            click_ripple: false,
        },
        markers: Vec::new(),
    }
}

#[test]
fn rejects_missing_screen_video_material() {
    let ir = ir_with_screen(5_000_000, false);
    assert!(resolve_screen_context(&ir, 0).is_err());
}

#[test]
fn short_timeline_clamps_annotation_span_within_visible_duration() {
    let ir = ir_with_screen(1_500_000, true);
    let ctx = resolve_screen_context(&ir, 500_000).expect("valid screen context");
    let (s, e) = resolve_annotation_source_span(&ir, &ctx).expect("clamped span");
    assert_eq!((s, e), (0, 1_500_000));
}
