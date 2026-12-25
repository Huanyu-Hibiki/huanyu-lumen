//! Contract tests for v0.2 slice V2-1:
//! - `Canvas::framing_mode` (`Option<FramingMode>`) backward compatibility with v0.1 JSON
//!   and golden `project_fingerprint`
//! - `VALID_CANVAS_ASPECTS`, `canonical_canvas_dimensions`, and `Command::SetCanvasLayout`
//! - `VALID_CAMERA_LAYOUTS` including `"split_top"`
//! - `resolve_stage_layout` unified stage geometry & subtitle safe areas

use lumen_ir::{
    ApplyPolicy, Background, BackgroundKind, Canvas, Command, EditorSession, FramingMode, IrError,
    ProjectIr, StageLayout, SubtitleSafeArea, Transaction, VALID_CAMERA_LAYOUTS,
    VALID_CANVAS_ASPECTS, WebcamStageSlot, canonical_canvas_dimensions, resolve_stage_layout,
};

const V01_PROJECT_JSON: &str = include_str!("fixtures/project-v2.json");
const V01_GOLDEN_FINGERPRINT: &str =
    "sha256:5d03c1d07ccc9483a2796615ea20ccbb5300ecf19025dd16d7279ab9ecd7b486";

fn v01_ir() -> ProjectIr {
    serde_json::from_str(V01_PROJECT_JSON).expect("v0.1 project.json must deserialize")
}

fn make_canvas(
    width: u32,
    height: u32,
    aspect: &str,
    padding_ratio: f32,
    framing: Option<FramingMode>,
) -> Canvas {
    Canvas {
        width,
        height,
        fps: 60,
        aspect: aspect.into(),
        background: Background {
            kind: BackgroundKind::Gradient,
            angle_deg: 135,
            stops: vec!["#131b2e".into(), "#090d17".into()],
        },
        padding_ratio,
        corner_radius_px: 16.0,
        shadow_intensity: 0.35,
        framing_mode: framing,
    }
}

fn commit_proposal(session: &mut EditorSession, cmd: Command) {
    session
        .commit(Transaction {
            policy: ApplyPolicy::Proposal,
            expected_project: None,
            expected_context: None,
            summary: cmd.name().into(),
            commands: vec![cmd],
        })
        .expect("stage proposal");
    session.accept_proposal().expect("accept proposal");
}

#[test]
fn v01_project_without_framing_mode_roundtrips_and_keeps_fingerprint() {
    assert!(
        !V01_PROJECT_JSON.contains("framing_mode"),
        "fixture must omit framing_mode to represent v0.1 files"
    );

    let ir = v01_ir();
    assert_eq!(ir.canvas.framing_mode, None);
    assert_eq!(ir.canvas.effective_framing_mode(), FramingMode::FitCard);
    assert_eq!(ir.project_fingerprint().as_str(), V01_GOLDEN_FINGERPRINT);
    let serialized = serde_json::to_string(&ir).expect("serialize ProjectIr");
    assert!(!serialized.contains("framing_mode"));
    let reparsed: ProjectIr = serde_json::from_str(&serialized).expect("reparse ProjectIr");
    assert_eq!(
        reparsed.project_fingerprint().as_str(),
        V01_GOLDEN_FINGERPRINT
    );
}

#[test]
fn canvas_aspects_and_framing_defaults() {
    assert_eq!(VALID_CANVAS_ASPECTS, ["16:9", "9:16", "1:1"]);
    assert_eq!(canonical_canvas_dimensions("16:9"), Some((1920, 1080)));
    assert_eq!(canonical_canvas_dimensions("9:16"), Some((1080, 1920)));
    assert_eq!(canonical_canvas_dimensions("1:1"), Some((1080, 1080)));
    assert_eq!(canonical_canvas_dimensions("4:3"), None);

    assert_eq!(
        FramingMode::default_for_aspect("16:9"),
        FramingMode::FitCard
    );
    assert_eq!(
        FramingMode::default_for_aspect("9:16"),
        FramingMode::SmartCrop
    );
    assert_eq!(
        FramingMode::default_for_aspect("1:1"),
        FramingMode::SmartCrop
    );
    assert_eq!(
        FramingMode::default_for_aspect("unknown"),
        FramingMode::FitCard
    );
    assert!(VALID_CAMERA_LAYOUTS.contains(&"split_top"));
}

#[test]
fn set_canvas_layout_validates_updates_and_undoes_to_v01() {
    let mut session = EditorSession::new(v01_ir());
    let orig_canvas_json = serde_json::to_string(&session.ir().canvas).unwrap();
    let orig_fp = session.project_fingerprint();

    let cmd = Command::SetCanvasLayout {
        aspect: "9:16".into(),
        framing_mode: None,
    };
    assert_eq!(cmd.name(), "set_canvas_layout");
    assert!(!cmd.is_immediate_safe());

    let tx = |policy, cmd: Command| Transaction {
        policy,
        expected_project: None,
        expected_context: None,
        summary: cmd.name().into(),
        commands: vec![cmd],
    };
    let immediate_err = session
        .commit(tx(ApplyPolicy::Immediate, cmd.clone()))
        .expect_err("SetCanvasLayout must not be immediate-safe");
    assert!(matches!(
        immediate_err,
        IrError::ImmediateNotAllowed {
            command: "set_canvas_layout"
        }
    ));

    let bad = Command::SetCanvasLayout {
        aspect: "4:3".into(),
        framing_mode: None,
    };
    let invalid_err = session
        .commit(tx(ApplyPolicy::Proposal, bad))
        .expect_err("invalid aspect must be rejected");
    assert!(matches!(invalid_err, IrError::InvalidCanvasAspect { .. }));

    // Default framing mode for 9:16 is SmartCrop.
    commit_proposal(&mut session, cmd);
    assert_eq!(session.ir().canvas.aspect, "9:16");
    assert_eq!(
        (session.ir().canvas.width, session.ir().canvas.height),
        (1080, 1920)
    );
    assert_eq!(
        session.ir().canvas.framing_mode,
        Some(FramingMode::SmartCrop)
    );

    // Undo restores v0.1 canvas byte-for-byte and exact fingerprint.
    session.undo().expect("undo SetCanvasLayout");
    assert_eq!(
        serde_json::to_string(&session.ir().canvas).unwrap(),
        orig_canvas_json
    );
    assert_eq!(session.ir().canvas.framing_mode, None);
    assert_eq!(session.project_fingerprint(), orig_fp);

    // Explicit framing override is preserved.
    let fit = Command::SetCanvasLayout {
        aspect: "9:16".into(),
        framing_mode: Some(FramingMode::FitCard),
    };
    commit_proposal(&mut session, fit);
    assert_eq!(session.ir().canvas.framing_mode, Some(FramingMode::FitCard));

    // 1:1 defaults to SmartCrop with 1080x1080.
    let sq = Command::SetCanvasLayout {
        aspect: "1:1".into(),
        framing_mode: None,
    };
    commit_proposal(&mut session, sq);
    assert_eq!(
        (
            session.ir().canvas.aspect.as_str(),
            session.ir().canvas.width,
            session.ir().canvas.height
        ),
        ("1:1", 1080, 1080)
    );
    assert_eq!(
        session.ir().canvas.framing_mode,
        Some(FramingMode::SmartCrop)
    );
}

#[test]
fn resolve_stage_layout_matches_16_9_golden_card_rect() {
    let cases = [
        (1920, 1080, 0.06, 16.0 / 9.0, [0.06, 0.06], [0.88, 0.88]),
        (1920, 1080, 0.0, 16.0 / 9.0, [0.0, 0.0], [1.0, 1.0]),
        // 4:3 video in 16:9 canvas with 0.06 padding -> size_w=0.66, origin_x=0.17
        (1920, 1080, 0.06, 4.0 / 3.0, [0.17, 0.06], [0.66, 0.88]),
        // 21:9 (7:3) wide video in 16:9 canvas with 0.06 padding
        (
            1920,
            1080,
            0.06,
            7.0 / 3.0,
            [0.06, (1.0 - 0.670_476_2) * 0.5],
            [0.88, 0.670_476_2],
        ),
    ];
    let assert_uv = |got: [f32; 2], want: [f32; 2]| {
        assert!(
            (got[0] - want[0]).abs() < 1e-6 && (got[1] - want[1]).abs() < 1e-6,
            "got {got:?} want {want:?}"
        );
    };
    for (w, h, pad, aspect, exp_origin, exp_size) in cases {
        let canvas = make_canvas(w, h, "16:9", pad, None);
        let layout: StageLayout = resolve_stage_layout(&canvas, aspect, "pip_auto_avoid", true);
        assert_eq!(layout.framing_mode, FramingMode::FitCard);
        assert_eq!(layout.split_webcam_rect_uv, None);
        assert_eq!(layout.effective_camera_layout, "pip_auto_avoid");
        assert_uv(layout.card_origin_uv, exp_origin);
        assert_uv(layout.card_size_uv, exp_size);
        let exp_safe = SubtitleSafeArea {
            max_width_ratio: 0.80,
            bottom_margin_ratio: 0.055,
            center_x_uv: 0.5,
        };
        assert_eq!(layout.subtitle_safe, exp_safe);
    }

    // Even if SmartCrop is explicitly passed for 16:9, non-split_top keeps FitCard geometry.
    let canvas_forced = make_canvas(1920, 1080, "16:9", 0.06, Some(FramingMode::SmartCrop));
    let forced = resolve_stage_layout(&canvas_forced, 4.0 / 3.0, "pip_auto_avoid", true);
    assert_eq!(forced.framing_mode, FramingMode::FitCard);
    assert!((forced.card_origin_uv[0] - 0.17).abs() < 1e-6);
    assert!((forced.card_size_uv[0] - 0.66).abs() < 1e-6);
}

#[test]
fn resolve_stage_layout_handles_portrait_square_and_split_top_degradation() {
    // 9:16 SmartCrop fills padded box so shader crops without stretching.
    let portrait_smart = make_canvas(1080, 1920, "9:16", 0.04, None);
    let ps = resolve_stage_layout(&portrait_smart, 16.0 / 9.0, "pip_auto_avoid", true);
    assert_eq!(ps.framing_mode, FramingMode::SmartCrop);
    assert!(
        (ps.card_origin_uv[0] - 0.04).abs() < 1e-6
            && (ps.card_origin_uv[1] - 0.04).abs() < 1e-6
            && (ps.card_size_uv[0] - 0.92).abs() < 1e-6
            && (ps.card_size_uv[1] - 0.92).abs() < 1e-6
    );
    assert_eq!(ps.split_webcam_rect_uv, None);
    let port_safe = SubtitleSafeArea {
        max_width_ratio: 0.86,
        bottom_margin_ratio: 0.15,
        center_x_uv: 0.5,
    };
    assert_eq!(ps.subtitle_safe, port_safe);

    // 9:16 FitCard preserves 16:9 aspect inside padded portrait box.
    // box_w = 0.88 * 1080 = 950.4, h = 950.4 / (16/9) = 534.6 -> size_h = 0.2784375
    let portrait_fit = make_canvas(1080, 1920, "9:16", 0.06, Some(FramingMode::FitCard));
    let pf = resolve_stage_layout(&portrait_fit, 16.0 / 9.0, "pip_fixed", true);
    assert_eq!(pf.framing_mode, FramingMode::FitCard);
    assert_eq!(pf.effective_camera_layout, "pip_fixed");
    assert!((pf.card_origin_uv[0] - 0.06).abs() < 1e-6);
    assert!((pf.card_size_uv[0] - 0.88).abs() < 1e-6);
    assert!((pf.card_size_uv[1] - 0.278_437_5).abs() < 1e-6);
    assert!((pf.card_origin_uv[1] - (1.0 - 0.278_437_5) * 0.5).abs() < 1e-6);

    // 9:16 split_top with camera: top 35% webcam, bottom 65% main screen.
    let split = resolve_stage_layout(&portrait_smart, 16.0 / 9.0, "split_top", true);
    assert_eq!(split.effective_camera_layout, "split_top");
    assert_eq!(split.split_webcam_rect_uv, Some([0.0, 0.0, 1.0, 0.35]));
    assert_eq!(
        split.split_webcam_slot(),
        Some(WebcamStageSlot {
            rect_uv: [0.0, 0.0, 1.0, 0.35]
        })
    );
    assert!(
        (split.card_origin_uv[0] - 0.0).abs() < 1e-6
            && (split.card_origin_uv[1] - 0.35).abs() < 1e-6
            && (split.card_size_uv[0] - 1.0).abs() < 1e-6
            && (split.card_size_uv[1] - 0.65).abs() < 1e-6
    );

    // 9:16 split_top with FitCard fits 16:9 inside bottom 65% pane (1080 x 1248).
    let split_fit = resolve_stage_layout(&portrait_fit, 16.0 / 9.0, "split_top", true);
    assert_eq!(split_fit.effective_camera_layout, "split_top");
    assert_eq!(split_fit.split_webcam_rect_uv, Some([0.0, 0.0, 1.0, 0.35]));
    assert!(
        (split_fit.card_origin_uv[0] - 0.0).abs() < 1e-6
            && (split_fit.card_size_uv[0] - 1.0).abs() < 1e-6
            && (split_fit.card_size_uv[1] - 0.316_406_25).abs() < 1e-6
            && (split_fit.card_origin_uv[1] - (0.35 + (0.65 - 0.316_406_25) * 0.5)).abs() < 1e-6
    );

    // 9:16 split_top without camera degrades deterministically to hidden.
    let split_no_cam = resolve_stage_layout(&portrait_smart, 16.0 / 9.0, "split_top", false);
    assert_eq!(split_no_cam.effective_camera_layout, "hidden");
    assert_eq!(split_no_cam.split_webcam_rect_uv, None);
    assert!(
        (split_no_cam.card_origin_uv[1] - 0.04).abs() < 1e-6
            && (split_no_cam.card_size_uv[1] - 0.92).abs() < 1e-6
    );

    // 16:9 split_top with camera degrades deterministically to pip_auto_avoid.
    let landscape = make_canvas(1920, 1080, "16:9", 0.06, None);
    let split_land = resolve_stage_layout(&landscape, 16.0 / 9.0, "split_top", true);
    assert_eq!(split_land.effective_camera_layout, "pip_auto_avoid");
    assert_eq!(split_land.split_webcam_rect_uv, None);
    assert!(
        (split_land.card_origin_uv[0] - 0.06).abs() < 1e-6
            && (split_land.card_size_uv[0] - 0.88).abs() < 1e-6
    );

    // 1:1 SmartCrop fills padded box with square safe area.
    let square = make_canvas(1080, 1080, "1:1", 0.05, None);
    let sq = resolve_stage_layout(&square, 16.0 / 9.0, "split_top", true);
    assert_eq!(sq.framing_mode, FramingMode::SmartCrop);
    assert_eq!(sq.effective_camera_layout, "pip_auto_avoid");
    assert_eq!(sq.split_webcam_rect_uv, None);
    assert!((sq.card_origin_uv[0] - 0.05).abs() < 1e-6 && (sq.card_size_uv[0] - 0.90).abs() < 1e-6);
    let sq_safe = SubtitleSafeArea {
        max_width_ratio: 0.84,
        bottom_margin_ratio: 0.09,
        center_x_uv: 0.5,
    };
    assert_eq!(sq.subtitle_safe, sq_safe);
}

#[test]
fn eval_camera_supports_split_top_on_portrait_and_degrades_elsewhere() {
    use lumen_ir::{
        Material, MaterialKind, Payload, Segment, SegmentAnchor, TimeUs, Track, TrackKind,
        eval_camera,
    };
    let mut ir = v01_ir();
    ir.materials.insert(
        "m_cam".into(),
        Material {
            kind: MaterialKind::CameraVideo,
            rel_path: "media/camera.mp4".into(),
            width: Some(1280),
            height: Some(720),
            sample_rate: None,
            channels: None,
            duration_us: TimeUs(1_000_000),
            origin_us: TimeUs(0),
            has_cursor_baked: None,
        },
    );
    let split_cam = |ir: &mut ProjectIr, mat_id: &str| {
        ir.tracks.retain(|t| t.kind != TrackKind::Camera);
        ir.tracks.push(Track {
            id: "t_cam_test".into(),
            kind: TrackKind::Camera,
            segments: vec![Segment {
                id: "s_cam_test".into(),
                anchor: SegmentAnchor::Media {
                    material_id: mat_id.into(),
                    source: [TimeUs(0), TimeUs(1_000_000)],
                    speed: 1.0,
                },
                payload: Payload::Camera {
                    layout: "split_top".into(),
                    shape: "circle".into(),
                    mirror: true,
                    size: 0.25,
                    margin: 0.035,
                    cutout: false,
                },
            }],
        });
    };
    split_cam(&mut ir, "m_cam");

    // 16:9 degrades split_top to pip_auto_avoid (split_top: false, keeps circle).
    let land = eval_camera(&ir, TimeUs(100_000)).expect("landscape camera");
    assert!(!land.split_top && land.circular && land.mirror);
    assert!((land.layout.size - 0.25).abs() < 1e-6);

    // 9:16 activates split_top (split_top: true, rectangular, full-pane layout).
    ir.canvas.aspect = "9:16".into();
    (ir.canvas.width, ir.canvas.height) = (1080, 1920);
    let port = eval_camera(&ir, TimeUs(100_000)).expect("portrait camera");
    assert!(port.split_top && !port.circular && port.mirror);
    assert_eq!((port.layout.size, port.layout.margin), (1.0, 0.0));
    assert_eq!(port.stage_layout_key(), "split_top");
    assert_eq!(land.stage_layout_key(), "pip_auto_avoid");

    // Non-CameraVideo material referenced by split_top must degrade to None.
    split_cam(&mut ir, "m_screen");
    assert_eq!(eval_camera(&ir, TimeUs(100_000)), None);
    split_cam(&mut ir, "m_missing");
    assert_eq!(eval_camera(&ir, TimeUs(100_000)), None);
}
