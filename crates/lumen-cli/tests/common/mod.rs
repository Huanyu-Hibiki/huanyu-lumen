//! Shared fixture for the black-box CLI tests: builds a minimal but fully
//! verified `.lumenproj` (tiny fake media bytes — `open_and_verify` only
//! hashes, never decodes) so each test binary owns an isolated, cheap package.
//! Each test binary compiles this module separately, so not every helper is
//! referenced from every binary.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

use lumen_ir::{
    Background, BackgroundKind, Canvas, CursorStyle, Fingerprint, Material, MaterialKind, Payload,
    ProjectIr, Segment, SegmentAnchor, SourceAnchor, Telemetry, Track, TrackKind, Transcript,
    WordSpan, sha256,
};

pub const SUBTITLE_TEXT: &str = "点击部暑按钮";
pub const SUBTITLE_FIXED_TEXT: &str = "点击部署按钮";
pub const STEP_ID: &str = "p1";
pub const SUBTITLE_ID: &str = "u1";

/// Spawns the `lumen` binary and parses its stdout as the JSON envelope.
pub fn run_lumen(args: &[&str]) -> (i32, serde_json::Value) {
    let out = Command::new(env!("CARGO_BIN_EXE_lumen"))
        .args(args)
        .output()
        .expect("spawn lumen");
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "stdout is not a JSON envelope: {e}; stdout={:?}",
            String::from_utf8_lossy(&out.stdout)
        )
    });
    (out.status.code().unwrap_or(-1), json)
}

/// The `error.code` of a failure envelope.
pub fn error_code(json: &serde_json::Value) -> &str {
    json["error"]["code"]
        .as_str()
        .expect("error envelope carries code")
}

/// Builds one isolated package and returns `(proj, project_fp, context_fp)`,
/// with the project fingerprint fetched through the CLI itself (black-box).
pub fn fixture(tmp: &Path) -> (String, String, String) {
    let root = tmp.join("proj.lumenproj");
    write_package(&root);
    let ctx_fp = context_fingerprint_of(&root);
    let (code, json) = run_lumen(&["context", root.to_str().unwrap()]);
    assert_eq!(code, 0, "context must succeed: {json}");
    let project_fp = json["data"]["project_fingerprint"]
        .as_str()
        .expect("project_fingerprint")
        .to_owned();
    (
        root.to_str().unwrap().to_owned(),
        project_fp,
        ctx_fp.to_string(),
    )
}

/// Writes a verified package at `root` and returns its fingerprints.
pub fn write_package(root: &Path) -> (Fingerprint, Fingerprint) {
    std::fs::create_dir_all(root.join("media")).expect("media dir");
    std::fs::create_dir_all(root.join("telemetry")).expect("telemetry dir");

    let ir = fixture_ir();
    let project_bytes =
        serde_json::to_vec_pretty(&ir).expect("ProjectIr serialization cannot fail");
    std::fs::write(root.join("project.json"), &project_bytes).expect("project.json");

    let screen = b"fake-mp4-screen-bytes";
    let mic = b"fake-wav-mic-bytes";
    let input = b"";
    let semantic = b"";
    let ctx_fingerprint = lumen_ir::context_fingerprint(&lumen_ir::ContextInputs {
        input_jsonl: input,
        semantic_jsonl: semantic,
        transcript_json: None,
    });
    std::fs::write(root.join("media/screen.mp4"), screen).expect("screen");
    std::fs::write(root.join("media/mic.wav"), mic).expect("mic");
    std::fs::write(root.join("telemetry/input.jsonl"), input).expect("input");
    std::fs::write(root.join("telemetry/semantic.jsonl"), semantic).expect("semantic");

    let mut files = BTreeMap::new();
    files.insert("media/screen.mp4".to_owned(), sha256(screen));
    files.insert("media/mic.wav".to_owned(), sha256(mic));
    files.insert("telemetry/input.jsonl".to_owned(), sha256(input));
    files.insert("telemetry/semantic.jsonl".to_owned(), sha256(semantic));
    let manifest = lumen_ir::Manifest {
        schema_version: 2,
        generator: lumen_ir::Generator {
            name: "lumen-cli-test".into(),
            version: "0.1.0".into(),
        },
        encoder_profile: BTreeMap::new(),
        files,
    };
    let manifest_bytes =
        serde_json::to_vec_pretty(&manifest).expect("manifest serialization cannot fail");
    std::fs::write(root.join("manifest.json"), &manifest_bytes).expect("manifest.json");

    (ir.project_fingerprint(), ctx_fingerprint)
}

/// Recomputes the package context fingerprint exactly like `open_and_verify` does.
pub fn context_fingerprint_of(root: &Path) -> Fingerprint {
    let ir_bytes = std::fs::read(root.join("project.json")).expect("project.json");
    let ir: ProjectIr = serde_json::from_slice(&ir_bytes).expect("parse project.json");
    let input = std::fs::read(root.join(&ir.telemetry.input)).expect("input");
    let semantic = std::fs::read(root.join(&ir.telemetry.semantic)).expect("semantic");
    lumen_ir::context_fingerprint(&lumen_ir::ContextInputs {
        input_jsonl: &input,
        semantic_jsonl: &semantic,
        transcript_json: None,
    })
}

pub fn fixture_ir() -> ProjectIr {
    let mut materials = BTreeMap::new();
    materials.insert(
        "m_screen".to_owned(),
        Material {
            kind: MaterialKind::ScreenVideo,
            rel_path: "media/screen.mp4".into(),
            width: Some(640),
            height: Some(360),
            sample_rate: None,
            channels: None,
            duration_us: lumen_ir::TimeUs(2_000_000),
            origin_us: lumen_ir::TimeUs(0),
            has_cursor_baked: Some(false),
        },
    );
    materials.insert(
        "m_mic".to_owned(),
        Material {
            kind: MaterialKind::MicAudio,
            rel_path: "media/mic.wav".into(),
            width: None,
            height: None,
            sample_rate: Some(48_000),
            channels: Some(1),
            duration_us: lumen_ir::TimeUs(2_000_000),
            origin_us: lumen_ir::TimeUs(0),
            has_cursor_baked: None,
        },
    );

    let words = vec![
        WordSpan {
            word: "点击".into(),
            source: [lumen_ir::TimeUs(200_000), lumen_ir::TimeUs(500_000)],
            confidence: 0.95,
            corrected_from: None,
        },
        WordSpan {
            word: "部暑".into(),
            source: [lumen_ir::TimeUs(500_000), lumen_ir::TimeUs(900_000)],
            confidence: 0.62,
            corrected_from: None,
        },
        WordSpan {
            word: "按钮".into(),
            source: [lumen_ir::TimeUs(900_000), lumen_ir::TimeUs(1_600_000)],
            confidence: 0.95,
            corrected_from: None,
        },
    ];

    ProjectIr {
        schema_version: 2,
        project_id: "lumen-cli-test-package".into(),
        canvas: Canvas {
            width: 640,
            height: 360,
            fps: 30,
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
            engine: "test".into(),
        },
        tracks: vec![
            Track {
                id: "t_main".into(),
                kind: TrackKind::MainVideo,
                segments: vec![Segment {
                    id: "s1".into(),
                    anchor: SegmentAnchor::Media {
                        material_id: "m_screen".into(),
                        source: [lumen_ir::TimeUs(0), lumen_ir::TimeUs(2_000_000)],
                        speed: 1.0,
                    },
                    payload: Payload::Plain,
                }],
            },
            Track {
                id: "t_audio".into(),
                kind: TrackKind::Audio,
                segments: vec![Segment {
                    id: "a1".into(),
                    anchor: SegmentAnchor::Media {
                        material_id: "m_mic".into(),
                        source: [lumen_ir::TimeUs(0), lumen_ir::TimeUs(2_000_000)],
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
                    id: SUBTITLE_ID.into(),
                    anchor: SegmentAnchor::Derived {
                        anchor: SourceAnchor {
                            kind: lumen_ir::AnchorKind::Source,
                            material_id: "m_mic".into(),
                            source: [lumen_ir::TimeUs(200_000), lumen_ir::TimeUs(1_600_000)],
                        },
                    },
                    payload: Payload::Subtitle {
                        text: SUBTITLE_TEXT.into(),
                        words,
                    },
                }],
            },
            Track {
                id: "t_step".into(),
                kind: TrackKind::Step,
                segments: vec![Segment {
                    id: STEP_ID.into(),
                    anchor: SegmentAnchor::Derived {
                        anchor: SourceAnchor {
                            kind: lumen_ir::AnchorKind::Source,
                            material_id: "m_screen".into(),
                            source: [lumen_ir::TimeUs(1_100_000), lumen_ir::TimeUs(1_900_000)],
                        },
                    },
                    payload: Payload::Step {
                        title: "Start".into(),
                        click_ids: vec!["clk_01".into()],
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
        markers: Vec::new(),
    }
}

/// A valid Proposal transaction with both CAS guards set, ready to submit.
pub fn valid_plan_json(project_fp: &str, context_fp: &str) -> String {
    serde_json::json!({
        "policy": "proposal",
        "expected_project": project_fp,
        "expected_context": context_fp,
        "summary": "rename step p1 via CLI",
        "commands": [
            { "kind": "set_step_title", "step_id": STEP_ID, "new_title": "Renamed" }
        ]
    })
    .to_string()
}
