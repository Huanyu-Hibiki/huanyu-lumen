use std::collections::BTreeMap;

use lumen_ir::{
    AnchorKind, ApplyPolicy, Background, BackgroundKind, Canvas, Command, CursorStyle,
    EditorSession, Generator, IrError, Manifest, Material, MaterialKind, MemProjectStore, Payload,
    ProjectIr, ProjectPackage, ProjectStore, SCHEMA_VERSION, Segment, SegmentAnchor, SourceAnchor,
    Telemetry, TimeUs, Track, TrackKind, Transaction, Transcript, WordSpan, sha256,
};

fn sample_ir() -> ProjectIr {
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
            duration_us: TimeUs(30_000_000),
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
            duration_us: TimeUs(30_000_000),
            origin_us: TimeUs(0),
            has_cursor_baked: None,
        },
    );
    ProjectIr {
        schema_version: SCHEMA_VERSION,
        project_id: "01TEST".into(),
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
            model: "none".into(),
            engine: "xtask-sample".into(),
        },
        tracks: vec![
            Track {
                id: "t_main".into(),
                kind: TrackKind::MainVideo,
                segments: vec![Segment {
                    id: "s1".into(),
                    anchor: SegmentAnchor::Media {
                        material_id: "m_screen".into(),
                        source: [TimeUs(0), TimeUs(30_000_000)],
                        speed: 1.0,
                    },
                    payload: Payload::Plain,
                }],
            },
            Track {
                id: "t_sub".into(),
                kind: TrackKind::Subtitle,
                segments: vec![sub_seg("u_old", "m_mic", 0, 1_000_000, "旧字幕")],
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

fn sub_seg(id: &str, material_id: &str, s: i64, e: i64, text: &str) -> Segment {
    Segment {
        id: id.into(),
        anchor: SegmentAnchor::Derived {
            anchor: SourceAnchor {
                kind: AnchorKind::Source,
                material_id: material_id.into(),
                source: [TimeUs(s), TimeUs(e)],
            },
        },
        payload: Payload::Subtitle {
            text: text.into(),
            words: vec![WordSpan {
                word: text.into(),
                source: [TimeUs(s), TimeUs(e)],
                confidence: 0.95,
                corrected_from: None,
            }],
        },
    }
}

#[test]
fn replace_subtitles_requires_proposal_and_is_single_undo_step() {
    let mut session = EditorSession::new(sample_ir());
    let orig_ir = session.ir().clone();
    let new_segs = vec![
        sub_seg("u1", "m_mic", 500_000, 1_500_000, "你好"),
        sub_seg("u2", "m_mic", 2_000_000, 3_500_000, "Deploy"),
    ];

    let immediate = Transaction {
        policy: ApplyPolicy::Immediate,
        expected_project: None,
        expected_context: None,
        summary: "replace".into(),
        commands: vec![Command::ReplaceSubtitles {
            engine: "whisper-vulkan".into(),
            model: "ggml-small".into(),
            segments: new_segs.clone(),
        }],
    };
    assert!(matches!(
        session.commit(immediate),
        Err(IrError::ImmediateNotAllowed {
            command: "replace_subtitles"
        })
    ));

    let proposal = Transaction {
        policy: ApplyPolicy::Proposal,
        expected_project: None,
        expected_context: None,
        summary: "replace".into(),
        commands: vec![Command::ReplaceSubtitles {
            engine: "whisper-vulkan".into(),
            model: "ggml-small".into(),
            segments: new_segs,
        }],
    };
    session.commit(proposal).expect("stage");
    assert_eq!(session.ir(), &orig_ir, "staged must not mutate IR");
    session.accept_proposal().expect("accept");
    assert_eq!(session.ir().transcript.engine, "whisper-vulkan");
    assert_eq!(session.ir().transcript.model, "ggml-small");
    assert_eq!(
        session
            .ir()
            .track(TrackKind::Subtitle)
            .unwrap()
            .segments
            .len(),
        2
    );

    session.undo().expect("single undo");
    assert_eq!(session.ir(), &orig_ir);
}

#[test]
fn replace_subtitles_rejects_invalid_segments_without_mutating_ir() {
    let orig = sample_ir();
    let mut session = EditorSession::new(orig.clone());

    let bad_cases = vec![
        // Non-subtitle payload
        vec![Segment {
            id: "bad_payload".into(),
            anchor: SegmentAnchor::Derived {
                anchor: SourceAnchor {
                    kind: AnchorKind::Source,
                    material_id: "m_mic".into(),
                    source: [TimeUs(0), TimeUs(1_000_000)],
                },
            },
            payload: Payload::Plain,
        }],
        // Non-derived anchor
        vec![Segment {
            id: "bad_anchor".into(),
            anchor: SegmentAnchor::Media {
                material_id: "m_mic".into(),
                source: [TimeUs(0), TimeUs(1_000_000)],
                speed: 1.0,
            },
            payload: Payload::Subtitle {
                text: "x".into(),
                words: vec![],
            },
        }],
        // Unknown material ID
        vec![sub_seg("bad_mat", "m_nope", 0, 1_000_000, "x")],
        // Out-of-bounds segment span
        vec![sub_seg("bad_oob", "m_mic", 0, 40_000_000, "x")],
        // Word outside segment span
        vec![Segment {
            id: "bad_word".into(),
            anchor: SegmentAnchor::Derived {
                anchor: SourceAnchor {
                    kind: AnchorKind::Source,
                    material_id: "m_mic".into(),
                    source: [TimeUs(100_000), TimeUs(500_000)],
                },
            },
            payload: Payload::Subtitle {
                text: "x".into(),
                words: vec![WordSpan {
                    word: "x".into(),
                    source: [TimeUs(0), TimeUs(600_000)],
                    confidence: 0.9,
                    corrected_from: None,
                }],
            },
        }],
    ];

    for bad in bad_cases {
        let tx = Transaction {
            policy: ApplyPolicy::Proposal,
            expected_project: None,
            expected_context: None,
            summary: "bad".into(),
            commands: vec![Command::ReplaceSubtitles {
                engine: "mock".into(),
                model: "ggml-small".into(),
                segments: bad,
            }],
        };
        assert!(
            matches!(session.commit(tx), Err(IrError::InvalidSubtitle { .. })),
            "expected InvalidSubtitle rejection"
        );
        assert_eq!(session.ir(), &orig, "IR must remain unchanged");
    }
}

#[test]
fn persist_transcript_updates_manifest_and_context_fingerprint_and_reopens_cleanly() {
    let ir = sample_ir();
    let mut store = MemProjectStore::new();
    let screen = b"screen-mp4-bytes";
    let mic = b"mic-wav-bytes";
    let input = b"{\"t_us\":0,\"kind\":\"move\",\"u\":0.1,\"v\":0.1}\n";
    let semantic = b"{\"t_us\":0,\"trigger\":\"click\",\"vocabulary\":[\"Deploy\"]}\n";
    store.insert("media/screen-000.mp4", screen.as_slice());
    store.insert("media/mic.wav", mic.as_slice());
    store.insert("telemetry/input.jsonl", input.as_slice());
    store.insert("telemetry/semantic.jsonl", semantic.as_slice());
    store.save(&ir).expect("save ir");

    let mut files = BTreeMap::new();
    files.insert("media/screen-000.mp4".into(), sha256(screen));
    files.insert("media/mic.wav".into(), sha256(mic));
    files.insert("telemetry/input.jsonl".into(), sha256(input));
    files.insert("telemetry/semantic.jsonl".into(), sha256(semantic));
    let manifest = Manifest {
        schema_version: SCHEMA_VERSION,
        generator: Generator {
            name: "test".into(),
            version: "0.1.0".into(),
        },
        encoder_profile: BTreeMap::new(),
        files,
    };
    store
        .write_atomic(
            "manifest.json",
            &serde_json::to_vec_pretty(&manifest).expect("manifest json"),
        )
        .expect("write manifest");

    let opened_before = ProjectPackage::open_and_verify(&store).expect("initial open");
    let old_ctx = opened_before.project.context_fingerprint();

    let raw_v1 = br#"{"engine":"mock","model":"ggml-small","language":"zh+en","segments":[]}"#;
    let ctx_v1 = ProjectPackage::persist_transcript(&mut store, "transcript/raw.json", raw_v1)
        .expect("persist v1");
    assert_ne!(ctx_v1, old_ctx);
    let reopened_v1 = ProjectPackage::open_and_verify(&store).expect("reopen v1");
    assert_eq!(reopened_v1.project.context_fingerprint(), ctx_v1);

    let raw_v2 =
        br#"{"engine":"whisper-vulkan","model":"ggml-small","language":"zh","segments":[]}"#;
    let ctx_v2 = ProjectPackage::persist_transcript(&mut store, "transcript/raw.json", raw_v2)
        .expect("persist v2");
    assert_ne!(ctx_v2, ctx_v1);
    let reopened_v2 = ProjectPackage::open_and_verify(&store).expect("reopen v2");
    assert_eq!(reopened_v2.project.context_fingerprint(), ctx_v2);
}
