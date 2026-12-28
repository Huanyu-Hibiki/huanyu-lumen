//! Contract test verifying that a completed ASR job submitted for Project A
//! is still persisted to Project A when the user switches to Project B before polling.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use huanyu_lumen_lib::asr_service::AsrService;
use huanyu_lumen_lib::timeline_session::TimelineSession;
use lumen_asr::{
    AsrEngine, AsrError, AsrJobStatus, AsrRequest, LanguageHint, ModelStore, TranscriptDocument,
    TranscriptSegment,
};
use lumen_ir::{
    Background, BackgroundKind, Canvas, CursorStyle, DirProjectStore, Generator, Manifest,
    Material, MaterialKind, Payload, ProjectIr, ProjectStore, SCHEMA_VERSION, Segment,
    SegmentAnchor, Telemetry, TimeUs, Track, TrackKind, Transcript, sha256,
};

struct InstantMockEngine;

impl AsrEngine for InstantMockEngine {
    fn backend_id(&self) -> &'static str {
        "mock"
    }
    fn is_available(&self) -> bool {
        true
    }
    fn transcribe(&self, _req: &AsrRequest) -> Result<TranscriptDocument, AsrError> {
        Ok(TranscriptDocument {
            engine: "mock".into(),
            model: "test-model".into(),
            language: "en".into(),
            segments: vec![TranscriptSegment {
                source: [TimeUs(0), TimeUs(1_000_000)],
                text: "preserved transcript".into(),
                words: Vec::new(),
            }],
        })
    }
}

fn minimal_wav_16k_1s() -> Vec<u8> {
    let samples = 16_000_u32;
    let data_bytes = samples * 2;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16_u32.to_le_bytes());
    wav.extend_from_slice(&1_u16.to_le_bytes());
    wav.extend_from_slice(&1_u16.to_le_bytes());
    wav.extend_from_slice(&16_000_u32.to_le_bytes());
    wav.extend_from_slice(&(16_000_u32 * 2).to_le_bytes());
    wav.extend_from_slice(&2_u16.to_le_bytes());
    wav.extend_from_slice(&16_u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    wav.resize(44 + data_bytes as usize, 0);
    wav
}

fn make_pkg(root: &Path, id: &str) -> ProjectIr {
    std::fs::create_dir_all(root.join("media")).unwrap();
    std::fs::create_dir_all(root.join("telemetry")).unwrap();
    let wav = minimal_wav_16k_1s();
    std::fs::write(root.join("media/screen-000.mp4"), b"video").unwrap();
    std::fs::write(root.join("media/mic.wav"), &wav).unwrap();
    std::fs::write(root.join("telemetry/input.jsonl"), b"").unwrap();
    std::fs::write(root.join("telemetry/semantic.jsonl"), b"").unwrap();

    let ir = ProjectIr {
        schema_version: SCHEMA_VERSION,
        project_id: id.into(),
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
        materials: BTreeMap::from([
            (
                "m_screen".into(),
                Material {
                    kind: MaterialKind::ScreenVideo,
                    rel_path: "media/screen-000.mp4".into(),
                    duration_us: TimeUs(1_000_000),
                    origin_us: TimeUs(0),
                    width: Some(1920),
                    height: Some(1080),
                    sample_rate: None,
                    channels: None,
                    has_cursor_baked: Some(false),
                },
            ),
            (
                "m_mic".into(),
                Material {
                    kind: MaterialKind::MicAudio,
                    rel_path: "media/mic.wav".into(),
                    duration_us: TimeUs(1_000_000),
                    origin_us: TimeUs(0),
                    width: None,
                    height: None,
                    sample_rate: Some(16_000),
                    channels: Some(1),
                    has_cursor_baked: None,
                },
            ),
        ]),
        tracks: vec![Track {
            id: "t_main".into(),
            kind: TrackKind::MainVideo,
            segments: vec![Segment {
                id: "seg_0".into(),
                anchor: SegmentAnchor::Media {
                    material_id: "m_screen".into(),
                    source: [TimeUs(0), TimeUs(1_000_000)],
                    speed: 1.0,
                },
                payload: Payload::Plain,
            }],
        }],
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
    };
    let mut store = DirProjectStore::open(root);
    store.save(&ir).unwrap();
    let manifest = Manifest {
        schema_version: SCHEMA_VERSION,
        generator: Generator {
            name: "test".into(),
            version: "0.1.0".into(),
        },
        encoder_profile: BTreeMap::new(),
        files: BTreeMap::from([
            ("media/screen-000.mp4".into(), sha256(b"video")),
            ("media/mic.wav".into(), sha256(&wav)),
            ("telemetry/input.jsonl".into(), sha256(b"")),
            ("telemetry/semantic.jsonl".into(), sha256(b"")),
        ]),
    };
    store
        .write_atomic("manifest.json", &serde_json::to_vec(&manifest).unwrap())
        .unwrap();
    ir
}

#[test]
fn completed_transcript_persists_to_origin_project_after_switching() {
    let dir = tempfile::tempdir().unwrap();
    let proj_a = dir.path().join("a.lumenproj");
    let proj_b = dir.path().join("b.lumenproj");
    let ir_a = make_pkg(&proj_a, "proj-a");
    let _ir_b = make_pkg(&proj_b, "proj-b");

    let svc = AsrService::new(
        ModelStore::new(dir.path().join("models")),
        Arc::new(InstantMockEngine),
    );
    svc.start_transcription(&proj_a, &ir_a, "test-model", LanguageHint::Auto)
        .expect("submit A");
    assert!(matches!(svc.wait_idle(), AsrJobStatus::Completed { .. }));

    let mut session_b = TimelineSession::open_package_persisting(&proj_b).unwrap();
    let res = svc.poll_and_apply(&proj_b, &mut session_b).unwrap();
    assert!(!res.applied, "must not apply A's transcript into B");
    assert!(
        !proj_b.join("transcript/raw.json").exists(),
        "B must stay untouched"
    );
    let raw_a = std::fs::read_to_string(proj_a.join("transcript/raw.json"))
        .expect("A must receive the completed transcript on disk");
    assert!(raw_a.contains("preserved transcript"), "{raw_a}");
    let proj_a_json = std::fs::read_to_string(proj_a.join("project.json")).unwrap();
    assert!(
        proj_a_json.contains("preserved transcript"),
        "{proj_a_json}"
    );
}
