//! Contract tests for v0.2 slice V2-2 (`CursorTrack` window events, `ViewportCrop`,
//! `eval_reframe_viewport` deadzone, bounded pan, L3 guard, zoom precedence, proptests).

use lumen_ir::{
    AnchorKind, Canvas, CursorTrack, FramingMode, Payload, ProjectIr, Segment, SegmentAnchor,
    SourceAnchor, StageLayout, TimeUs, TrackKind, ViewportCrop, ZoomOrigin, eval_reframe_viewport,
    eval_zoom, resolve_stage_layout,
};
use proptest::prelude::*;

fn make_canvas(aspect: &str, framing_mode: Option<FramingMode>, padding_ratio: f32) -> Canvas {
    let (width, height) = match aspect {
        "9:16" => (1080, 1920),
        "1:1" => (1080, 1080),
        _ => (1920, 1080),
    };
    let mut canvas: ProjectIr = serde_json::from_str(include_str!("fixtures/project-v2.json"))
        .expect("fixture must deserialize");
    canvas.canvas.width = width;
    canvas.canvas.height = height;
    canvas.canvas.aspect = aspect.into();
    canvas.canvas.padding_ratio = padding_ratio;
    canvas.canvas.framing_mode = framing_mode;
    canvas.canvas
}

fn make_ir(canvas: Canvas, screen_origin_us: i64, zoom_segments: Vec<Segment>) -> ProjectIr {
    let mut ir: ProjectIr = serde_json::from_str(include_str!("fixtures/project-v2.json"))
        .expect("fixture must deserialize");
    ir.canvas = canvas;
    if let Some(m) = ir.materials.get_mut("m_screen") {
        m.origin_us = TimeUs(screen_origin_us);
    }
    if let Some(t) = ir.track_mut(TrackKind::Zoom) {
        t.segments = zoom_segments;
    }
    ir
}

fn zoom_seg(
    id: &str,
    range_us: [i64; 2],
    rect: [f32; 4],
    scale: f32,
    easing_us: [i64; 2],
    origin: ZoomOrigin,
) -> Segment {
    Segment {
        id: id.into(),
        anchor: SegmentAnchor::Derived {
            anchor: SourceAnchor {
                kind: AnchorKind::Source,
                material_id: "m_screen".into(),
                source: [TimeUs(range_us[0]), TimeUs(range_us[1])],
            },
        },
        payload: Payload::Zoom {
            rect,
            scale,
            easing_in_us: TimeUs(easing_us[0]),
            easing_out_us: TimeUs(easing_us[1]),
            origin,
        },
    }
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

fn eval_16_9(ir: &ProjectIr, cursor: &CursorTrack, t_us: i64, stage: &StageLayout) -> ViewportCrop {
    eval_reframe_viewport(ir, cursor, "m_screen", TimeUs(t_us), 16.0 / 9.0, stage)
}

#[test]
fn cursor_track_accessors_parse_moves_clicks_and_window_events() {
    let jsonl = br#"{"kind":"move","t_us":200000,"u":0.7,"v":0.4}
{"kind":"window_change","t_us":500000}
{"kind":"window","t_us":150000,"name":"Editor","page":1}
{"kind":"down","t_us":100000,"button":"left","u":0.2,"v":0.3}
{"kind":"down","t_us":50000,"button":"left","u":0.1,"v":0.1}
{"kind":"move","t_us":0,"u":0.5,"v":0.5}
not-json
"#;
    let track = CursorTrack::parse_jsonl(jsonl);
    assert_eq!(track.clicks_us(), &[50_000, 100_000]);
    assert_eq!(track.window_changes_us(), &[150_000, 500_000]);
    assert_eq!(track.moves().len(), 4);
    assert!(track.moves().windows(2).all(|w| w[0].t_us <= w[1].t_us));
}

#[test]
fn fit_card_16_9_matches_eval_zoom_identically() {
    let canvas = make_canvas("16:9", None, 0.06);
    let stage = resolve_stage_layout(&canvas, 16.0 / 9.0, "pip_auto_avoid", true);
    let z1 = zoom_seg(
        "z1",
        [1_000_000, 4_000_000],
        [0.2, 0.25, 0.3, 0.2],
        2.0,
        [300_000, 300_000],
        ZoomOrigin::SemanticAuto,
    );
    let ir = make_ir(canvas.clone(), 0, vec![z1]);
    let cursor = CursorTrack::parse_jsonl(br#"{"kind":"move","t_us":0,"u":0.95,"v":0.9}"#);
    for t in [0, 500_000, 1_150_000, 2_500_000, 3_850_000, 5_000_000] {
        let z = eval_zoom(&ir, "m_screen", TimeUs(t));
        let crop = eval_16_9(&ir, &cursor, t, &stage);
        let from_layout = ViewportCrop::from_zoom_and_layout(z, &canvas, 16.0 / 9.0, &stage);
        assert_eq!(
            (crop.center_x, crop.center_y, crop.scale_x, crop.scale_y),
            (z.center_x, z.center_y, z.scale, z.scale)
        );
        assert_eq!(from_layout, crop);
    }
}

#[test]
fn smart_crop_preserves_video_to_card_aspect_ratio_without_stretch() {
    let cases = [
        ("9:16", 0.0, "pip_auto_avoid", 16.0 / 9.0),
        ("9:16", 0.04, "split_top", 16.0 / 9.0),
        ("1:1", 0.05, "pip_auto_avoid", 16.0 / 9.0),
        ("1:1", 0.0, "pip_auto_avoid", 0.5),
    ];
    for (aspect, pad, cam_layout, video_aspect) in cases {
        let canvas = make_canvas(aspect, Some(FramingMode::SmartCrop), pad);
        let stage = resolve_stage_layout(&canvas, video_aspect, cam_layout, true);
        let ir = make_ir(canvas.clone(), 0, vec![]);
        let crop = eval_reframe_viewport(
            &ir,
            &CursorTrack::default(),
            "m_screen",
            TimeUs(0),
            video_aspect,
            &stage,
        );
        assert_strict_bounds(crop);
        let card_aspect = (stage.card_size_uv[0] * canvas.width as f32)
            / (stage.card_size_uv[1] * canvas.height as f32);
        assert!(((crop.scale_x / crop.scale_y) - (video_aspect / card_aspect)).abs() < 1e-4);
    }
    let portrait = make_canvas("9:16", Some(FramingMode::SmartCrop), 0.0);
    let stage = resolve_stage_layout(&portrait, 16.0 / 9.0, "hidden", false);
    let crop = ViewportCrop::from_zoom_and_layout(
        lumen_ir::EvaluatedZoom {
            center_x: 0.5,
            center_y: 0.5,
            scale: 1.5,
        },
        &portrait,
        16.0 / 9.0,
        &stage,
    );
    assert!(
        (crop.scale_x - (256.0 / 81.0) * 1.5).abs() < 1e-4 && (crop.scale_y - 1.5).abs() < 1e-4
    );
}

#[test]
fn deadzone_jitter_produces_exact_zero_displacement() {
    let canvas = make_canvas("9:16", Some(FramingMode::SmartCrop), 0.0);
    let stage = resolve_stage_layout(&canvas, 16.0 / 9.0, "hidden", false);
    let ir = make_ir(canvas, 0, vec![]);
    let jsonl = b"{\"kind\":\"move\",\"t_us\":0,\"u\":0.50,\"v\":0.50}\n{\"kind\":\"move\",\"t_us\":100000,\"u\":0.57,\"v\":0.74}\n{\"kind\":\"move\",\"t_us\":200000,\"u\":0.43,\"v\":0.26}\n{\"kind\":\"move\",\"t_us\":300000,\"u\":0.56,\"v\":0.70}\n{\"kind\":\"move\",\"t_us\":400000,\"u\":0.44,\"v\":0.30}\n";
    let cursor = CursorTrack::parse_jsonl(jsonl);
    for t in [0, 100_000, 200_000, 300_000, 400_000, 1_000_000] {
        let crop = eval_16_9(&ir, &cursor, t, &stage);
        assert_eq!((crop.center_x, crop.center_y), (0.5, 0.5), "t={t}");
    }
}

#[test]
fn cursor_exit_pans_smoothly_with_bounded_velocity_and_clamps() {
    let canvas = make_canvas("9:16", Some(FramingMode::SmartCrop), 0.0);
    let stage = resolve_stage_layout(&canvas, 16.0 / 9.0, "hidden", false);
    let ir = make_ir(canvas, 0, vec![]);
    let jsonl = b"{\"kind\":\"move\",\"t_us\":0,\"u\":1.0,\"v\":0.5}\n{\"kind\":\"move\",\"t_us\":1000000,\"u\":1.0,\"v\":0.5}\n";
    let cursor = CursorTrack::parse_jsonl(jsonl);
    let mut prev = eval_16_9(&ir, &cursor, 0, &stage);
    assert_eq!(prev.center_x, 0.5);
    let dt_us = 50_000_i64;
    for k in 1..=20 {
        let cur = eval_16_9(&ir, &cursor, k * dt_us, &stage);
        assert_strict_bounds(cur);
        let dist = ((cur.center_x - prev.center_x).powi(2)
            + (cur.center_y - prev.center_y).powi(2))
        .sqrt();
        assert!(
            dist <= 1.2 * (dt_us as f32 / 1_000_000.0) + 1e-4,
            "step={dist}"
        );
        prev = cur;
    }
    assert!((prev.center_x - (1.0 - 0.5 / prev.scale_x)).abs() < 1e-3);
    assert_eq!(prev.center_y, 0.5);
}

#[test]
fn window_change_within_300ms_suppresses_chase_without_back_jump() {
    let canvas = make_canvas("9:16", Some(FramingMode::SmartCrop), 0.0);
    let stage = resolve_stage_layout(&canvas, 16.0 / 9.0, "hidden", false);
    let ir = make_ir(canvas, 0, vec![]);
    for kind in ["window", "window_change"] {
        let jsonl = format!(
            "{{\"kind\":\"move\",\"t_us\":0,\"u\":0.95,\"v\":0.5}}\n{{\"kind\":\"move\",\"t_us\":100000,\"u\":0.95,\"v\":0.5}}\n{{\"kind\":\"{kind}\",\"t_us\":150000}}\n{{\"kind\":\"move\",\"t_us\":200000,\"u\":0.05,\"v\":0.5}}\n{{\"kind\":\"move\",\"t_us\":400000,\"u\":0.05,\"v\":0.5}}\n{{\"kind\":\"move\",\"t_us\":600000,\"u\":0.05,\"v\":0.5}}\n"
        );
        let cursor = CursorTrack::parse_jsonl(jsonl.as_bytes());
        let before_wc = eval_16_9(&ir, &cursor, 100_000, &stage);
        let at_wc = eval_16_9(&ir, &cursor, 150_000, &stage);
        assert!(at_wc.center_x > before_wc.center_x);
        for t in [200_000, 300_000, 449_999, 450_000] {
            let during = eval_16_9(&ir, &cursor, t, &stage);
            assert_eq!(
                (during.center_x, during.center_y),
                (at_wc.center_x, at_wc.center_y)
            );
        }
        assert!(eval_16_9(&ir, &cursor, 600_000, &stage).center_x < at_wc.center_x);
    }
}

#[test]
fn user_manual_zoom_overrides_semantic_auto_and_avoids_clipping_rect() {
    let canvas = make_canvas("9:16", Some(FramingMode::SmartCrop), 0.0);
    let stage = resolve_stage_layout(&canvas, 16.0 / 9.0, "hidden", false);
    let auto_cue = zoom_seg(
        "z_auto",
        [1_000_000, 5_000_000],
        [0.05, 0.2, 0.15, 0.2],
        2.0,
        [200_000, 200_000],
        ZoomOrigin::SemanticAuto,
    );
    let manual_cue = zoom_seg(
        "z_manual",
        [2_000_000, 4_000_000],
        [0.60, 0.30, 0.25, 0.20],
        2.0,
        [200_000, 200_000],
        ZoomOrigin::UserManual,
    );
    let ir = make_ir(canvas, 500_000, vec![auto_cue, manual_cue]);
    let cursor = CursorTrack::parse_jsonl(
        br#"{"kind":"move","t_us":0,"u":0.05,"v":0.5}
{"kind":"move","t_us":3500000,"u":0.05,"v":0.5}"#,
    );
    let crop = eval_16_9(&ir, &cursor, 3_000_000, &stage);
    assert_strict_bounds(crop);
    assert!((crop.center_x - 0.725).abs() < 1e-4 && (crop.center_y - 0.40).abs() < 1e-4);
    assert!(
        crop.center_x - 0.5 / crop.scale_x <= 0.60 + 1e-4
            && crop.center_x + 0.5 / crop.scale_x >= 0.85 - 1e-4
    );
    assert!(
        crop.center_y - 0.5 / crop.scale_y <= 0.30 + 1e-4
            && crop.center_y + 0.5 / crop.scale_y >= 0.50 - 1e-4
    );
    assert!(((crop.scale_x / crop.scale_y) - (256.0 / 81.0)).abs() < 1e-4);
}

#[test]
fn card_and_source_uv_round_trip_and_clamp_handles_non_finite() {
    let clamped = ViewportCrop::clamp_bounds(f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::NAN);
    assert_eq!(clamped, ViewportCrop::IDENTITY);

    let canvas = make_canvas("9:16", Some(FramingMode::SmartCrop), 0.0);
    let stage = resolve_stage_layout(&canvas, 16.0 / 9.0, "hidden", false);
    let ir = make_ir(canvas, 0, vec![]);
    let cursor = CursorTrack::default();
    for bad_aspect in [f32::NAN, f32::INFINITY, 0.0, -1.5] {
        let crop = eval_reframe_viewport(&ir, &cursor, "m_screen", TimeUs(0), bad_aspect, &stage);
        assert_strict_bounds(crop);
    }

    let crop = ViewportCrop::clamp_bounds(0.95, 0.1, 3.2, 1.4);
    assert_strict_bounds(crop);
    for (su, sv) in [(0.1, 0.2), (0.5, 0.5), (0.85, 0.73), (0.99, 0.01)] {
        let (cu, cv) = crop.source_uv_to_card_uv(su, sv);
        let (ru, rv) = crop.card_uv_to_source_uv(cu, cv);
        assert!(
            (ru - su).abs() < 1e-5 && (rv - sv).abs() < 1e-5,
            "round-trip mismatch: ({su},{sv}) -> ({cu},{cv}) -> ({ru},{rv})"
        );
    }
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
                zoom_seg(
                    &format!("z{i}"),
                    [s, s + len],
                    [x, y, w, h],
                    scale,
                    [ein, eout],
                    origin,
                )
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
        let ir = make_ir(canvas.clone(), 0, zooms);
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
        let ir = make_ir(canvas, 0, vec![]);
        let (a, b) = (eval_16_9(&ir, &cursor, t1, &stage), eval_16_9(&ir, &cursor, t1 + dt, &stage));
        let dist = ((b.center_x - a.center_x).powi(2) + (b.center_y - a.center_y).powi(2)).sqrt();
        let max_step = 1.2_f32 * (dt as f32 / 1_000_000.0);
        prop_assert!(dist <= max_step + 1e-4, "dt={dt}: dist={dist} > max_step={max_step}");
    }
}
