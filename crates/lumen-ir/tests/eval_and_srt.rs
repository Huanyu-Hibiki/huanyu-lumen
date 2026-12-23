//! Contract tests for M1-4 slice 4 IR additions:
//! `Command::SetCameraLayout`, `manual_zoom_from_rect`, `eval_zoom`,
//! `eval_camera`, and `export_srt` (project + clamp to `timeline_duration`).
//!
//! Independent truth sources:
//! - the §5.2 literal fixture (`fixtures/project-v2.json`)
//! - hand-computed SubRip timestamps (`HH:MM:SS,mmm`) from integer µs
//! - decision P6 (4 webcam layouts) and P7 (`UserManual` zoom lock)

use lumen_ir::{
    AnchorKind, ApplyPolicy, Command, EditorSession, IrError, NormRect, Payload, PipCorner,
    ProjectIr, Segment, SegmentAnchor, SourceAnchor, TimeUs, TrackKind, Transaction,
    VALID_CAMERA_LAYOUTS, WEBCAM_DWELL_HYSTERESIS_US, WordSpan, ZoomOrigin, eval_camera,
    eval_subtitle, eval_zoom, export_srt, manual_zoom_from_rect,
};

fn golden() -> ProjectIr {
    serde_json::from_str(include_str!("fixtures/project-v2.json"))
        .expect("architecture §5.2 literal project.json must deserialize")
}

fn commit(session: &mut EditorSession, command: Command) {
    session
        .commit(Transaction {
            policy: ApplyPolicy::Proposal,
            expected_project: None,
            expected_context: None,
            summary: command.name().into(),
            commands: vec![command],
        })
        .expect("stage command");
    session.accept_proposal().expect("accept command");
}

#[test]
fn set_camera_layout_validates_and_updates_camera_segment() {
    let mut session = EditorSession::new(golden());

    // Immediate policy must be rejected (changes picture).
    let immediate_err = session
        .commit(Transaction {
            policy: ApplyPolicy::Immediate,
            expected_project: None,
            expected_context: None,
            summary: "camera immediate".into(),
            commands: vec![Command::SetCameraLayout {
                segment_id: "c1".into(),
                layout: "pip_fixed".into(),
            }],
        })
        .expect_err("SetCameraLayout must not allow Immediate");
    assert!(matches!(
        immediate_err,
        IrError::ImmediateNotAllowed {
            command: "set_camera_layout"
        }
    ));

    // All 4 v0.1 layouts succeed.
    for layout in VALID_CAMERA_LAYOUTS {
        commit(
            &mut session,
            Command::SetCameraLayout {
                segment_id: "c1".into(),
                layout: layout.into(),
            },
        );
        let seg = session.ir().segment("c1").expect("c1 exists");
        match &seg.payload {
            Payload::Camera { layout: actual, .. } => assert_eq!(actual, layout),
            other => panic!("expected camera payload, got {other:?}"),
        }
    }

    // Invalid layout string rejected.
    let bad_err = session
        .commit(Transaction {
            policy: ApplyPolicy::Proposal,
            expected_project: None,
            expected_context: None,
            summary: "bad layout".into(),
            commands: vec![Command::SetCameraLayout {
                segment_id: "c1".into(),
                layout: "floating_orb".into(),
            }],
        })
        .expect_err("invalid camera layout must fail");
    assert!(matches!(bad_err, IrError::InvalidCameraLayout { .. }));

    // Non-camera segment rejected.
    let wrong_kind = session
        .commit(Transaction {
            policy: ApplyPolicy::Proposal,
            expected_project: None,
            expected_context: None,
            summary: "wrong segment kind".into(),
            commands: vec![Command::SetCameraLayout {
                segment_id: "s1".into(),
                layout: "hidden".into(),
            }],
        })
        .expect_err("non-camera segment must fail");
    assert!(matches!(
        wrong_kind,
        IrError::WrongSegmentKind {
            expected: "camera",
            ..
        }
    ));
}

#[test]
fn manual_zoom_from_rect_locks_user_manual_and_eval_zoom_interpolates() {
    let mut session = EditorSession::new(golden());
    let z_manual = manual_zoom_from_rect(
        "z_manual",
        "m_screen",
        [TimeUs(3_000_000), TimeUs(4_000_000)],
        NormRect {
            x: 0.25,
            y: 0.20,
            w: 0.45,
            h: 0.45,
        },
    );
    match z_manual.payload {
        Payload::Zoom { origin, scale, .. } => {
            assert_eq!(origin, ZoomOrigin::UserManual);
            assert!(
                (1.15..=2.2).contains(&scale),
                "scale {scale} must lie in [1.15, 2.2]"
            );
        }
        other => panic!("expected zoom payload, got {other:?}"),
    }
    commit(&mut session, Command::UpsertZoom { segment: z_manual });
    let ir = session.ir();

    // Outside any zoom cue -> identity.
    let out = eval_zoom(ir, "m_screen", TimeUs(1_000_000));
    assert_eq!((out.center_x, out.center_y, out.scale), (0.5, 0.5, 1.0));

    // Mid ease-in of manual cue (3.15s = halfway through 300ms ease-in):
    // scale is strictly between 1.0 and target (0.85 / 0.45 = 1.8889).
    let ease = eval_zoom(ir, "m_screen", TimeUs(3_150_000));
    assert!(
        ease.scale > 1.05 && ease.scale < 1.85,
        "ease-in scale {} should be smoothly between 1.0 and target",
        ease.scale
    );

    // Plateau at 3.5s: overlaps SemanticAuto z1 (2..6s), UserManual must win!
    let plateau = eval_zoom(ir, "m_screen", TimeUs(3_500_000));
    let expected_scale = 0.85_f32 / 0.45_f32;
    assert!(
        (plateau.scale - expected_scale).abs() < 0.01,
        "UserManual plateau scale {} must match {:.4} (not z1's 1.75)",
        plateau.scale,
        expected_scale
    );
    // Target centre (0.475, 0.425); half = 0.5/1.8889 = 0.2647 → unclamped.
    assert!((plateau.center_x - 0.475).abs() < 0.01);
    assert!((plateau.center_y - 0.425).abs() < 0.01);
}

#[test]
fn eval_camera_maps_all_four_layouts() {
    let mut session = EditorSession::new(golden());

    let auto = eval_camera(session.ir(), TimeUs(0)).expect("pip_auto_avoid visible");
    assert_eq!(auto.preferred, PipCorner::BottomRight);
    assert_eq!(auto.dwell_us, TimeUs(WEBCAM_DWELL_HYSTERESIS_US));

    commit(
        &mut session,
        Command::SetCameraLayout {
            segment_id: "c1".into(),
            layout: "pip_fixed".into(),
        },
    );
    let fixed = eval_camera(session.ir(), TimeUs(0)).expect("pip_fixed visible");
    assert_eq!(fixed.preferred, PipCorner::BottomRight);
    assert_eq!(fixed.dwell_us, TimeUs(0));

    commit(
        &mut session,
        Command::SetCameraLayout {
            segment_id: "c1".into(),
            layout: "fullscreen".into(),
        },
    );
    let full = eval_camera(session.ir(), TimeUs(0)).expect("fullscreen visible");
    assert_eq!(full.layout.size, 1.0);
    assert_eq!(full.layout.margin, 0.0);

    commit(
        &mut session,
        Command::SetCameraLayout {
            segment_id: "c1".into(),
            layout: "hidden".into(),
        },
    );
    assert!(eval_camera(session.ir(), TimeUs(0)).is_none());
}

#[test]
fn set_camera_cutout_toggles_with_undo_redo_and_omits_false_in_json() {
    let mut session = EditorSession::new(golden());
    assert!(!eval_camera(session.ir(), TimeUs(0)).unwrap().cutout);
    let json_off = serde_json::to_string(session.ir().segment("c1").unwrap()).unwrap();
    assert!(
        !json_off.contains("\"cutout\""),
        "false cutout must be omitted for golden compat"
    );

    commit(
        &mut session,
        Command::SetCameraCutout {
            segment_id: "c1".into(),
            cutout: true,
        },
    );
    assert!(eval_camera(session.ir(), TimeUs(0)).unwrap().cutout);
    let json_on = serde_json::to_string(session.ir().segment("c1").unwrap()).unwrap();
    assert!(json_on.contains("\"cutout\":true"));

    session.undo().unwrap();
    assert!(!eval_camera(session.ir(), TimeUs(0)).unwrap().cutout);
    session.redo().unwrap();
    assert!(eval_camera(session.ir(), TimeUs(0)).unwrap().cutout);
}

fn sub_seg(id: &str, material_id: &str, start_us: i64, end_us: i64, text: &str) -> Segment {
    Segment {
        id: id.into(),
        anchor: SegmentAnchor::Derived {
            anchor: SourceAnchor {
                kind: AnchorKind::Source,
                material_id: material_id.into(),
                source: [TimeUs(start_us), TimeUs(end_us)],
            },
        },
        payload: Payload::Subtitle {
            text: text.into(),
            words: vec![],
        },
    }
}

#[test]
fn export_srt_projects_subtitles_and_drops_ripple_deleted_cues() {
    // Case 1: subtitles anchored to m_screen across split + ripple-delete.
    // Delete [2s..5s] (3s removed): cue1 [0.5s..1.5s] unchanged,
    // cue2 [2.5s..4.0s] omitted, cue3 [6.0s..7.5s] shifts to [3.0s..4.5s].
    let mut ir = golden();
    ir.track_mut(TrackKind::Subtitle).unwrap().segments = vec![
        sub_seg("c1", "m_screen", 500_000, 1_500_000, "First"),
        sub_seg("c2", "m_screen", 2_500_000, 4_000_000, "Deleted"),
        sub_seg("c3", "m_screen", 6_000_000, 7_500_000, "Shifted"),
    ];
    let mut session = EditorSession::new(ir);
    commit(
        &mut session,
        Command::SplitMainAt {
            timeline_us: TimeUs(2_000_000),
        },
    );
    commit(
        &mut session,
        Command::SplitMainAt {
            timeline_us: TimeUs(5_000_000),
        },
    );
    // Segments: s1 [0..2s], s1_r [2..5s], s1_r_r [5..30s]
    commit(
        &mut session,
        Command::DeleteSegment {
            segment_id: "s1_r".into(),
        },
    );
    let srt_screen = export_srt(session.ir());
    let expected_screen = "\
1\n\
00:00:00,500 --> 00:00:01,500\n\
First\n\
\n\
2\n\
00:00:03,000 --> 00:00:04,500\n\
Shifted\n\
";
    assert_eq!(srt_screen, expected_screen);

    // Case 2: subtitles anchored to m_mic while main_video is shortened to 2s.
    // Cue [0.8s..3.6s] clamps to [0.8s..2.0s]; cue [9.2s..12.4s] is omitted.
    let mut ir_mic = golden();
    ir_mic.track_mut(TrackKind::Subtitle).unwrap().segments = vec![
        sub_seg("m1", "m_mic", 800_000, 3_600_000, "Clamped"),
        sub_seg("m2", "m_mic", 9_200_000, 12_400_000, "PastEnd"),
    ];
    let mut mic_session = EditorSession::new(ir_mic);
    commit(
        &mut mic_session,
        Command::SplitMainAt {
            timeline_us: TimeUs(2_000_000),
        },
    );
    commit(
        &mut mic_session,
        Command::DeleteSegment {
            segment_id: "s1_r".into(),
        },
    );
    let srt_mic = export_srt(mic_session.ir());
    let expected_mic = "\
1\n\
00:00:00,800 --> 00:00:02,000\n\
Clamped\n\
";
    assert_eq!(srt_mic, expected_mic);
}

#[test]
fn eval_subtitle_projects_active_cue_and_spoken_word_index() {
    let mut ir = golden();
    ir.track_mut(TrackKind::Subtitle).unwrap().segments = vec![Segment {
        id: "u1".into(),
        anchor: SegmentAnchor::Derived {
            anchor: SourceAnchor {
                kind: AnchorKind::Source,
                material_id: "m_mic".into(),
                source: [TimeUs(1_000_000), TimeUs(4_000_000)],
            },
        },
        payload: Payload::Subtitle {
            text: "点击Deploy部署".into(),
            words: vec![
                WordSpan {
                    word: "点击".into(),
                    source: [TimeUs(1_000_000), TimeUs(2_000_000)],
                    confidence: 0.95,
                    corrected_from: None,
                },
                WordSpan {
                    word: "Deploy".into(),
                    source: [TimeUs(2_000_000), TimeUs(3_000_000)],
                    confidence: 0.95,
                    corrected_from: None,
                },
                WordSpan {
                    word: "部署".into(),
                    source: [TimeUs(3_000_000), TimeUs(4_000_000)],
                    confidence: 0.95,
                    corrected_from: None,
                },
            ],
        },
    }];

    assert!(eval_subtitle(&ir, TimeUs(-100)).is_none());
    assert!(eval_subtitle(&ir, TimeUs(500_000)).is_none());
    assert!(eval_subtitle(&ir, TimeUs(4_500_000)).is_none());

    let w0 = eval_subtitle(&ir, TimeUs(1_200_000)).expect("word 0 active");
    assert_eq!(w0.cue_id, "u1");
    assert_eq!(w0.text, "点击Deploy部署");
    assert_eq!(w0.words, vec!["点击", "Deploy", "部署"]);
    assert_eq!(w0.active_word_index, Some(0));

    let w1 = eval_subtitle(&ir, TimeUs(2_500_000)).expect("word 1 active");
    assert_eq!(w1.active_word_index, Some(1));

    let w2 = eval_subtitle(&ir, TimeUs(3_900_000)).expect("word 2 active");
    assert_eq!(w2.active_word_index, Some(2));

    // After shortening main_video to 2 s, timestamps past 2 s must return None.
    let mut session = EditorSession::new(ir);
    commit(
        &mut session,
        Command::SplitMainAt {
            timeline_us: TimeUs(2_000_000),
        },
    );
    commit(
        &mut session,
        Command::DeleteSegment {
            segment_id: "s1_r".into(),
        },
    );
    assert!(eval_subtitle(session.ir(), TimeUs(2_500_000)).is_none());
    assert_eq!(
        eval_subtitle(session.ir(), TimeUs(1_500_000))
            .unwrap()
            .active_word_index,
        Some(0)
    );
}
