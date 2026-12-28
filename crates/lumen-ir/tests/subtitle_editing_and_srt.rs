use std::collections::BTreeMap;

use lumen_ir::{
    AnchorKind, ApplyPolicy, Background, BackgroundKind, Canvas, Command, CursorStyle,
    EditorSession, Material, MaterialKind, Payload, ProjectIr, SCHEMA_VERSION, Segment,
    SegmentAnchor, SourceAnchor, Telemetry, TimeUs, Track, TrackKind, Transaction, Transcript,
    WordSpan, export_srt,
};

fn test_ir() -> ProjectIr {
    let mut materials = BTreeMap::new();
    materials.insert(
        "m_screen".into(),
        Material {
            kind: MaterialKind::ScreenVideo,
            rel_path: "media/screen-000.mp4".into(),
            width: Some(1920),
            height: Some(1080),
            sample_rate: None,
            channels: None,
            duration_us: TimeUs(20_000_000),
            origin_us: TimeUs(0),
            has_cursor_baked: Some(false),
        },
    );
    materials.insert(
        "m_mic".into(),
        Material {
            kind: MaterialKind::MicAudio,
            rel_path: "media/mic.wav".into(),
            width: None,
            height: None,
            sample_rate: Some(48_000),
            channels: Some(1),
            duration_us: TimeUs(20_000_000),
            origin_us: TimeUs(0),
            has_cursor_baked: None,
        },
    );
    ProjectIr {
        schema_version: SCHEMA_VERSION,
        project_id: "01SUB".into(),
        canvas: Canvas {
            width: 1920,
            height: 1080,
            fps: 60,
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
            input: "telemetry/input.jsonl".into(),
            semantic: "telemetry/semantic.jsonl".into(),
        },
        transcript: Transcript {
            rel_path: "transcript/raw.json".into(),
            model: "ggml-small".into(),
            engine: "mock".into(),
        },
        tracks: vec![
            Track {
                id: "t_main".into(),
                kind: TrackKind::MainVideo,
                segments: vec![Segment {
                    id: "s1".into(),
                    anchor: SegmentAnchor::Media {
                        material_id: "m_screen".into(),
                        source: [TimeUs(0), TimeUs(20_000_000)],
                        speed: 1.0,
                    },
                    payload: Payload::Plain,
                }],
            },
            Track {
                id: "t_audio_mic".into(),
                kind: TrackKind::Audio,
                segments: vec![Segment {
                    id: "a1".into(),
                    anchor: SegmentAnchor::Media {
                        material_id: "m_mic".into(),
                        source: [TimeUs(0), TimeUs(20_000_000)],
                        speed: 1.0,
                    },
                    payload: Payload::Audio {
                        gain_db: 0.0,
                        muted: false,
                    },
                }],
            },
            Track {
                id: "t_sub".into(),
                kind: TrackKind::Subtitle,
                segments: vec![Segment {
                    id: "u1".into(),
                    anchor: SegmentAnchor::Derived {
                        anchor: SourceAnchor {
                            kind: AnchorKind::Source,
                            material_id: "m_mic".into(),
                            source: [TimeUs(1_000_000), TimeUs(5_000_000)],
                        },
                    },
                    payload: Payload::Subtitle {
                        text: "点击Deploy按钮部署".into(),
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
                                word: "按钮".into(),
                                source: [TimeUs(3_000_000), TimeUs(4_000_000)],
                                confidence: 0.95,
                                corrected_from: None,
                            },
                            WordSpan {
                                word: "部署".into(),
                                source: [TimeUs(4_000_000), TimeUs(5_000_000)],
                                confidence: 0.62,
                                corrected_from: Some("部暑".into()),
                            },
                        ],
                    },
                }],
            },
        ],
        cursor: CursorStyle {
            visible: true,
            smoothing: 0.35,
            size_scale: 1.15,
            click_ripple: true,
        },
        markers: vec![],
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
        .expect("stage");
    session.accept_proposal().expect("accept");
}

#[test]
fn set_subtitle_range_remaps_words_and_undoes() {
    let mut session = EditorSession::new(test_ir());
    let orig = session.ir().clone();

    commit_proposal(
        &mut session,
        Command::SetSubtitleRange {
            cue_id: "u1".into(),
            source: [TimeUs(2_000_000), TimeUs(4_000_000)],
        },
    );
    let seg = session.ir().segment("u1").unwrap();
    let SegmentAnchor::Derived { anchor } = &seg.anchor else {
        panic!("expected derived");
    };
    assert_eq!(anchor.source, [TimeUs(2_000_000), TimeUs(4_000_000)]);
    let Payload::Subtitle { words, .. } = &seg.payload else {
        panic!("expected subtitle");
    };
    let mut prev = 2_000_000;
    for w in words {
        assert!(
            w.source[0].0 >= prev && w.source[0].0 <= w.source[1].0 && w.source[1].0 <= 4_000_000
        );
        prev = w.source[1].0;
    }

    // Reversed and out-of-bounds ranges must be rejected.
    let bad = Transaction {
        policy: ApplyPolicy::Proposal,
        expected_project: None,
        expected_context: None,
        summary: "bad".into(),
        commands: vec![Command::SetSubtitleRange {
            cue_id: "u1".into(),
            source: [TimeUs(5_000_000), TimeUs(4_000_000)],
        }],
    };
    assert!(session.commit(bad).is_err());

    let oob = Transaction {
        policy: ApplyPolicy::Proposal,
        expected_project: None,
        expected_context: None,
        summary: "oob".into(),
        commands: vec![Command::SetSubtitleRange {
            cue_id: "u1".into(),
            source: [TimeUs(1_000_000), TimeUs(25_000_000)],
        }],
    };
    assert!(session.commit(oob).is_err());

    session.undo().expect("undo trim");
    assert_eq!(session.ir(), &orig);
}

#[test]
fn split_and_merge_subtitles_roundtrip_and_srt_compliance() {
    let mut session = EditorSession::new(test_ir());
    commit_proposal(
        &mut session,
        Command::SplitSubtitle {
            cue_id: "u1".into(),
            split_source_us: TimeUs(3_000_000),
        },
    );
    let sub = session.ir().track(TrackKind::Subtitle).unwrap();
    assert_eq!(sub.segments.len(), 2);
    assert_eq!(sub.segments[0].id, "u1");
    assert_eq!(sub.segments[1].id, "u1_r");

    let srt = export_srt(session.ir());
    assert!(srt.contains("1\n00:00:01,000 --> 00:00:03,000\n点击Deploy\n"));
    assert!(srt.contains("2\n00:00:03,000 --> 00:00:05,000\n按钮部署\n"));

    commit_proposal(
        &mut session,
        Command::MergeSubtitles {
            first_cue_id: "u1".into(),
            second_cue_id: "u1_r".into(),
        },
    );
    let sub = session.ir().track(TrackKind::Subtitle).unwrap();
    assert_eq!(sub.segments.len(), 1);
    let merged_srt = export_srt(session.ir());
    assert!(merged_srt.starts_with("1\n00:00:01,000 --> 00:00:05,000\n点击Deploy按钮部署\n"));
}

#[test]
fn resolve_subtitle_correction_accepts_and_reverts_immediately() {
    let mut session = EditorSession::new(test_ir());
    let orig = session.ir().clone();

    // Immediate policy is allowed for ResolveSubtitleCorrection.
    session
        .commit(Transaction {
            policy: ApplyPolicy::Immediate,
            expected_project: None,
            expected_context: None,
            summary: "revert".into(),
            commands: vec![Command::ResolveSubtitleCorrection {
                cue_id: "u1".into(),
                word_index: 3,
                accept: false,
            }],
        })
        .expect("revert immediate");
    let Payload::Subtitle { text, words } = &session.ir().segment("u1").unwrap().payload else {
        panic!("expected subtitle");
    };
    assert_eq!(words[3].word, "部暑");
    assert_eq!(words[3].corrected_from, None);
    assert_eq!(text, "点击Deploy按钮部暑");

    // Undo restores the proposed correction.
    session.undo().expect("undo revert");
    assert_eq!(session.ir(), &orig);

    // Accept locks "部署" and clears corrected_from.
    session
        .commit(Transaction {
            policy: ApplyPolicy::Immediate,
            expected_project: None,
            expected_context: None,
            summary: "accept".into(),
            commands: vec![Command::ResolveSubtitleCorrection {
                cue_id: "u1".into(),
                word_index: 3,
                accept: true,
            }],
        })
        .expect("accept immediate");
    let Payload::Subtitle { text, words } = &session.ir().segment("u1").unwrap().payload else {
        panic!("expected subtitle");
    };
    assert_eq!(words[3].word, "部署");
    assert_eq!(words[3].corrected_from, None);
    assert_eq!(text, "点击Deploy按钮部署");
}
