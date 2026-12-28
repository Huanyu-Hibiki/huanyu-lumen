use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use lumen_ir::{
    Background, BackgroundKind, Canvas, CursorStyle, FramingMode, Material, MaterialKind, Payload,
    ProjectIr, SCHEMA_VERSION, Segment, SegmentAnchor, Telemetry, TimeUs, Track, TrackKind,
    Transcript,
};

use super::{
    CursorTrackCache, FramingInputs, load_cursor_track_with_cache, resolve_active_framing,
};

#[test]
fn split_top_without_camera_file_falls_back_to_hidden_and_cache_reuses_arc() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let input_path = tmp.path().join("input.jsonl");
    std::fs::write(&input_path, b"").expect("write input");
    let cache = Mutex::new(CursorTrackCache::default());
    let first = load_cursor_track_with_cache(&cache, &input_path);
    let second = load_cursor_track_with_cache(&cache, &input_path);
    assert!(Arc::ptr_eq(&first, &second));

    let span = [TimeUs(0), TimeUs(5_000_000)];
    let ir = ProjectIr {
        schema_version: SCHEMA_VERSION,
        project_id: "split-top-missing-cam".into(),
        canvas: Canvas {
            width: 1080,
            height: 1920,
            fps: 60,
            aspect: "9:16".into(),
            background: Background {
                kind: BackgroundKind::Gradient,
                angle_deg: 0,
                stops: vec!["#000".into(), "#000".into()],
            },
            padding_ratio: 0.06,
            corner_radius_px: 16.0,
            shadow_intensity: 0.0,
            framing_mode: Some(FramingMode::SmartCrop),
        },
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
            visible: false,
            smoothing: 0.5,
            size_scale: 1.0,
            click_ripple: false,
        },
        markers: Vec::new(),
        materials: BTreeMap::from([
            (
                "m_screen".into(),
                Material {
                    kind: MaterialKind::ScreenVideo,
                    rel_path: "media/screen.mp4".into(),
                    duration_us: TimeUs(5_000_000),
                    origin_us: TimeUs(0),
                    width: Some(1920),
                    height: Some(1080),
                    sample_rate: None,
                    channels: None,
                    has_cursor_baked: Some(false),
                },
            ),
            (
                "m_cam".into(),
                Material {
                    kind: MaterialKind::CameraVideo,
                    rel_path: "media/cam.mp4".into(),
                    duration_us: TimeUs(5_000_000),
                    origin_us: TimeUs(0),
                    width: Some(1280),
                    height: Some(720),
                    sample_rate: None,
                    channels: None,
                    has_cursor_baked: None,
                },
            ),
        ]),
        tracks: vec![
            Track {
                id: "t_main".into(),
                kind: TrackKind::MainVideo,
                segments: vec![Segment {
                    id: "seg_0".into(),
                    anchor: SegmentAnchor::Media {
                        material_id: "m_screen".into(),
                        source: span,
                        speed: 1.0,
                    },
                    payload: Payload::Plain,
                }],
            },
            Track {
                id: "t_cam".into(),
                kind: TrackKind::Camera,
                segments: vec![Segment {
                    id: "cam_0".into(),
                    anchor: SegmentAnchor::Media {
                        material_id: "m_cam".into(),
                        source: span,
                        speed: 1.0,
                    },
                    payload: Payload::Camera {
                        layout: "split_top".into(),
                        shape: "rounded".into(),
                        mirror: false,
                        size: 0.25,
                        margin: 0.04,
                        cutout: false,
                    },
                }],
            },
        ],
    };

    let missing = FramingInputs {
        cursor_track: Arc::clone(&first),
        has_camera_file: false,
    };
    let f_missing = resolve_active_framing(&ir, &missing, "m_screen", 0, 0, 16.0 / 9.0);
    assert_eq!(f_missing.camera_layout, "hidden");
    assert!(!f_missing.has_camera);

    let present = FramingInputs {
        cursor_track: first,
        has_camera_file: true,
    };
    let f_present = resolve_active_framing(&ir, &present, "m_screen", 0, 0, 16.0 / 9.0);
    assert_eq!(f_present.camera_layout, "split_top");
    assert!(f_present.has_camera);
}
