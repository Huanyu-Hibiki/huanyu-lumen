//! `sample gen` assembly (plan M0-3): the package layout, the derived IR, and the
//! generator's own verification. Encoders are injected, so this test never touches
//! Media Foundation; the real encoder is exercised by `mf_encoder.rs` and the CLI gate.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use lumen_ir::{
    AnchorKind, DirProjectStore, EditorSession, Payload, ProjectIr, ProjectPackage, ProjectStore,
    SegmentAnchor, Track, TrackKind,
};
use lumen_media::{EncoderConfig, NullEncoder, VideoEncoder};
use tempfile::TempDir;
use xtask::sample::package::generate;

type Log = Arc<Mutex<Vec<(PathBuf, EncoderConfig, Vec<u8>)>>>;

/// Delegates to `NullEncoder` and reports its "file" when finalized.
struct LoggingEncoder {
    inner: Box<NullEncoder>,
    log: Log,
    path: PathBuf,
    config: EncoderConfig,
}

impl VideoEncoder for LoggingEncoder {
    fn write_frame(&mut self, pts_us: i64, nv12: &[u8]) -> Result<(), lumen_media::EncoderError> {
        self.inner.write_frame(pts_us, nv12)
    }

    fn finalize(self: Box<Self>) -> Result<(), lumen_media::EncoderError> {
        let output = self.inner.output();
        self.log
            .lock()
            .unwrap()
            .push((self.path.clone(), self.config, output));
        self.inner.finalize()
    }
}

fn factory(log: &Log) -> impl Fn(&Path, EncoderConfig) -> Box<dyn VideoEncoder> + '_ {
    move |path, config| {
        Box::new(LoggingEncoder {
            inner: Box::new(NullEncoder::new(config)),
            log: Arc::clone(log),
            path: path.to_path_buf(),
            config,
        })
    }
}

fn track(ir: &ProjectIr, kind: TrackKind) -> &Track {
    ir.track(kind)
        .unwrap_or_else(|| panic!("track {kind:?} missing"))
}

#[test]
fn the_full_sample_is_30s_of_frames_at_60_and_30_fps() {
    assert_eq!(xtask::sample::package::full_frame_counts(), (1_800, 900));
}

#[test]
fn short_prefix_assembly_lays_out_every_file_and_derives_the_ir() {
    let dir = TempDir::new().unwrap();
    let out = dir.path().join("Sample.lumenproj");
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let manifest = generate(&out, 30, 15, &factory(&log), "injected").unwrap();

    // Layout (architecture §5.1).
    for rel in [
        "project.json",
        "manifest.json",
        "media/screen-000.mp4",
        "media/camera.mp4",
        "media/mic.wav",
        "telemetry/input.jsonl",
        "telemetry/semantic.jsonl",
        "transcript/raw.json",
    ] {
        assert!(out.join(rel).is_file(), "{rel} missing");
    }
    assert!(
        !out.join(".cache").exists(),
        "the generator never writes caches"
    );

    // Encoders were asked for the right configurations and got the requested frames.
    let log = log.lock().unwrap();
    assert_eq!(log.len(), 2);
    let screen = log
        .iter()
        .find(|(p, _, _)| p.ends_with("screen-000.mp4"))
        .unwrap();
    assert_eq!(
        (screen.1.width, screen.1.height, screen.1.fps),
        (1920, 1080, 60)
    );
    assert_eq!(screen.2, b"null-encoder:1920x1080@60fps:30frames\n");
    let camera = log
        .iter()
        .find(|(p, _, _)| p.ends_with("camera.mp4"))
        .unwrap();
    assert_eq!(
        (camera.1.width, camera.1.height, camera.1.fps),
        (1920, 1080, 30)
    );
    assert_eq!(camera.2, b"null-encoder:1920x1080@30fps:15frames\n");
    drop(log);

    // The generator's own verification passes on the real directory.
    let store = DirProjectStore::open(&out);
    let pkg = ProjectPackage::open_and_verify(&store).unwrap();
    assert_eq!(pkg.manifest, manifest);
    assert_eq!(manifest.schema_version, 2);
    assert_eq!(manifest.generator.name, "huanyu-lumen-xtask");
    assert_eq!(
        manifest.files.len(),
        6,
        "media x3 + telemetry x2 + transcript x1"
    );
    let profile = |key: &str| manifest.encoder_profile.get(key).map(String::as_str);
    assert_eq!(profile("video"), Some("injected"));
    assert_eq!(profile("gop_us"), Some("1000000"));
    assert_eq!(profile("screen_fps"), Some("60"));
    assert_eq!(profile("camera_fps"), Some("30"));
    assert_eq!(profile("audio"), Some("pcm-s16le-48000-mono"));

    // The IR describes the full 30s screenplay regardless of how many frames were encoded.
    let ir = &pkg.project.ir;
    assert_eq!(
        (
            ir.canvas.width,
            ir.canvas.height,
            ir.canvas.fps,
            ir.canvas.aspect.as_str()
        ),
        (1920, 1080, 60, "16:9")
    );
    assert_eq!(ir.materials.len(), 3);
    let screen = &ir.materials["m_screen"];
    assert_eq!(
        (
            screen.rel_path.as_str(),
            screen.width,
            screen.height,
            screen.duration_us.0
        ),
        ("media/screen-000.mp4", Some(1920), Some(1080), 30_000_000)
    );
    assert_eq!(screen.has_cursor_baked, Some(false));
    let mic = &ir.materials["m_mic"];
    assert_eq!(
        (mic.sample_rate, mic.channels, mic.duration_us.0),
        (Some(48_000), Some(1), 30_000_000)
    );
    assert_eq!(ir.materials["m_camera"].rel_path, "media/camera.mp4");

    let main = track(ir, TrackKind::MainVideo);
    assert_eq!(main.segments.len(), 1);
    assert!(matches!(
        &main.segments[0].anchor,
        SegmentAnchor::Media { material_id, source, speed }
            if material_id == "m_screen" && source[0].0 == 0 && source[1].0 == 30_000_000 && *speed == 1.0
    ));
    assert!(matches!(
        &track(ir, TrackKind::Camera).segments[0].payload,
        Payload::Camera { layout, .. } if layout == "pip_auto_avoid"
    ));

    // Derived tracks come from the product's own planners.
    let zoom = track(ir, TrackKind::Zoom);
    assert_eq!(
        zoom.segments.len(),
        4,
        "four clusters cue, the post-switch click is suppressed"
    );
    assert!(zoom.segments.iter().all(|s| matches!(
        &s.anchor,
        SegmentAnchor::Derived { anchor } if anchor.material_id == "m_screen" && anchor.kind == AnchorKind::Source
    )));
    assert!(zoom.segments.iter().all(|s| matches!(
        &s.payload,
        Payload::Zoom {
            origin: lumen_ir::ZoomOrigin::SemanticAuto,
            ..
        }
    )));
    assert!(zoom.segments[0].id == "z1" && zoom.segments[3].id == "z4");
    assert_eq!(track(ir, TrackKind::Subtitle).segments.len(), 5);
    let steps = track(ir, TrackKind::Step);
    assert_eq!(steps.segments.len(), 5);
    assert!(matches!(&steps.segments[0].payload, Payload::Step { title, .. } if title == "Start"));

    // The mic track is a complete 30s 48kHz PCM16 mono WAV.
    let wav = store.read("media/mic.wav").unwrap();
    assert_eq!(wav.len(), 44 + 1_440_000 * 2);
    assert_eq!(&wav[0..4], b"RIFF");

    // The IR opens in a session and every derived item projects onto the untouched timeline.
    let session = EditorSession::new(ir.clone());
    assert_eq!(
        session.query_context(Default::default()).items.len(),
        4 + 5 + 5
    );
}

#[test]
fn generated_project_json_is_human_readable_and_the_paths_are_portable() {
    let dir = TempDir::new().unwrap();
    let out = dir.path().join("P.lumenproj");
    generate(
        &out,
        2,
        1,
        &factory(&Arc::new(Mutex::new(Vec::new()))),
        "injected",
    )
    .unwrap();
    let text = std::fs::read_to_string(out.join("project.json")).unwrap();
    assert!(
        text.contains("\n  \"schema_version\": 2,"),
        "pretty-printed"
    );
    let manifest = std::fs::read_to_string(out.join("manifest.json")).unwrap();
    for path in [
        "media/screen-000.mp4",
        "telemetry/input.jsonl",
        "transcript/raw.json",
    ] {
        assert!(
            manifest.contains(&format!("\"{path}\"")),
            "manifest lists {path}"
        );
    }
    assert!(
        !manifest.contains('\\'),
        "no backslash paths in the manifest"
    );
    assert!(!text.contains('\\'), "no backslash paths in project.json");
}

#[test]
fn regenerating_into_the_same_directory_is_reproducible() {
    let dir = TempDir::new().unwrap();
    let out = dir.path().join("R.lumenproj");
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let first = generate(&out, 2, 1, &factory(&log), "injected").unwrap();
    let second = generate(&out, 2, 1, &factory(&log), "injected").unwrap();
    // Null encoders produce identical "media", so the whole manifest is reproducible.
    assert_eq!(first, second);
    let store = DirProjectStore::open(&out);
    assert!(ProjectPackage::open_and_verify(&store).is_ok());
}
