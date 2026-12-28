//! Property tests split from `v02_reframe_viewport.rs` to keep every file `<= 400` lines.

use lumen_ir::{
    AnchorKind, Canvas, CursorTrack, FramingMode, Payload, ProjectIr, Segment, SegmentAnchor,
    SourceAnchor, TimeUs, TrackKind, ViewportCrop, ZoomOrigin, eval_reframe_viewport,
    resolve_stage_layout,
};
use proptest::prelude::*;

fn make_canvas(aspect: &str, framing_mode: Option<FramingMode>, padding_ratio: f32) -> Canvas {
    let (width, height) = match aspect {
        "9:16" => (1080, 1920),
        "1:1" => (1080, 1080),
        _ => (1920, 1080),
    };
    let mut ir: ProjectIr = serde_json::from_str(include_str!("fixtures/project-v2.json"))
        .expect("fixture must deserialize");
    ir.canvas.width = width;
    ir.canvas.height = height;
    ir.canvas.aspect = aspect.into();
    ir.canvas.padding_ratio = padding_ratio;
    ir.canvas.framing_mode = framing_mode;
    ir.canvas
}

fn make_ir(canvas: Canvas, zooms: Vec<Segment>) -> ProjectIr {
    let mut ir: ProjectIr = serde_json::from_str(include_str!("fixtures/project-v2.json"))
        .expect("fixture must deserialize");
    ir.canvas = canvas;
    if let Some(t) = ir.track_mut(TrackKind::Zoom) {
        t.segments = zooms;
    }
    ir
}

fn assert_strict_bounds(crop: ViewportCrop) {
    assert!(
        crop.center_x.is_finite()
            && crop.center_y.is_finite()
            && crop.scale_x.is_finite()
            && crop.scale_y.is_finite(),
        "crop must be finite: {crop:?}"
    );
    assert!(crop.scale_x >= 1.0 && crop.scale_y >= 1.0, "crop={crop:?}");
    let (left, right) = (
        crop.center_x - 0.5 / crop.scale_x,
        crop.center_x + 0.5 / crop.scale_x,
    );
    let (top, bottom) = (
        crop.center_y - 0.5 / crop.scale_y,
        crop.center_y + 0.5 / crop.scale_y,
    );
    assert!(
        left >= 0.0 && right <= 1.0 && top >= 0.0 && bottom <= 1.0,
        "{crop:?}"
    );
}

fn arb_zoom_segments() -> impl Strategy<Value = Vec<Segment>> {
    let range = (0_i64..=10_000_000, 0_i64..=3_000_000);
    let rect = (-0.5_f32..=1.5, -0.5_f32..=1.5, 0.0_f32..=1.2, 0.0_f32..=1.2);
    let params = (
        0.5_f32..=4.0,
        0_i64..=500_000,
        0_i64..=500_000,
        any::<bool>(),
    );
    prop::collection::vec((range, rect, params), 0..=5).prop_map(|items| {
        items
            .into_iter()
            .enumerate()
            .map(|(i, ((s, len), (x, y, w, h), (scale, ein, eout, man)))| {
                let origin = if man {
                    ZoomOrigin::UserManual
                } else {
                    ZoomOrigin::SemanticAuto
                };
                Segment {
                    id: format!("z{i}"),
                    anchor: SegmentAnchor::Derived {
                        anchor: SourceAnchor {
                            kind: AnchorKind::Source,
                            material_id: "m_screen".into(),
                            source: [TimeUs(s), TimeUs(s + len)],
                        },
                    },
                    payload: Payload::Zoom {
                        rect: [x, y, w, h],
                        scale,
                        easing_in_us: TimeUs(ein),
                        easing_out_us: TimeUs(eout),
                        origin,
                    },
                }
            })
            .collect()
    })
}

fn build_cursor(moves: Vec<(i64, f32, f32)>, windows: Vec<i64>) -> CursorTrack {
    let mut lines = Vec::with_capacity(moves.len() + windows.len());
    for (t, u, v) in moves {
        lines.push(format!(
            "{{\"kind\":\"move\",\"t_us\":{t},\"u\":{u},\"v\":{v}}}"
        ));
    }
    for (idx, wt) in windows.into_iter().enumerate() {
        let k = if idx % 2 == 0 {
            "window"
        } else {
            "window_change"
        };
        lines.push(format!("{{\"kind\":\"{k}\",\"t_us\":{wt}}}"));
    }
    CursorTrack::parse_jsonl(lines.join("\n").as_bytes())
}

proptest! {
    #[test]
    fn smart_crop_stays_finite_non_shrinking_and_strictly_in_bounds(
        aspect in prop_oneof![Just("16:9"), Just("9:16"), Just("1:1")],
        cam_layout in prop_oneof![Just("hidden"), Just("pip_auto_avoid"), Just("split_top")],
        pad in 0.0_f32..=0.4,
        video_aspect in 0.4_f32..=3.0,
        moves in prop::collection::vec((0_i64..=10_000_000, -0.2_f32..=1.2, -0.2_f32..=1.2), 0..=40),
        windows in prop::collection::vec(0_i64..=10_000_000, 0..=8),
        zooms in arb_zoom_segments(),
        query_us in -500_000_i64..=12_000_000,
    ) {
        let cursor = build_cursor(moves, windows);
        let canvas = make_canvas(aspect, Some(FramingMode::SmartCrop), pad);
        let stage = resolve_stage_layout(&canvas, video_aspect, cam_layout, true);
        let ir = make_ir(canvas.clone(), zooms);
        let crop = eval_reframe_viewport(&ir, &cursor, "m_screen", TimeUs(query_us), video_aspect, &stage);
        assert_strict_bounds(crop);
        if stage.framing_mode == FramingMode::SmartCrop {
            let card_aspect = (stage.card_size_uv[0] * canvas.width as f32) / (stage.card_size_uv[1] * canvas.height as f32);
            prop_assert!(((crop.scale_x / crop.scale_y) - (video_aspect / card_aspect)).abs() < 1e-3);
        }
    }

    #[test]
    fn idle_smart_crop_pan_velocity_is_bounded_between_any_two_timestamps(
        moves in prop::collection::vec((0_i64..=5_000_000, 0.0_f32..=1.0, 0.0_f32..=1.0), 0..=25),
        windows in prop::collection::vec(0_i64..=5_000_000, 0..=6),
        t1 in 0_i64..=5_000_000,
        dt in 1_i64..=1_000_000,
    ) {
        let cursor = build_cursor(moves, windows);
        let canvas = make_canvas("9:16", Some(FramingMode::SmartCrop), 0.0);
        let stage = resolve_stage_layout(&canvas, 16.0 / 9.0, "hidden", false);
        let ir = make_ir(canvas, vec![]);
        let a = eval_reframe_viewport(&ir, &cursor, "m_screen", TimeUs(t1), 16.0 / 9.0, &stage);
        let b = eval_reframe_viewport(&ir, &cursor, "m_screen", TimeUs(t1 + dt), 16.0 / 9.0, &stage);
        let dist = ((b.center_x - a.center_x).powi(2) + (b.center_y - a.center_y).powi(2)).sqrt();
        let max_step = 1.2_f32 * (dt as f32 / 1_000_000.0);
        prop_assert!(dist <= max_step + 1e-4, "dt={dt}: dist={dist} > max_step={max_step}");
    }
}
