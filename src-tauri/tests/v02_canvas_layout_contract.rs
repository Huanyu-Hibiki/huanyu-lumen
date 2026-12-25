//! Self-contained contract test for v0.2 non-destructive canvas layout switching.
//! Uses a temporary `.lumenproj` (zero dependency on untracked `.scratch/samples`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use huanyu_lumen_lib::timeline_session::TimelineSession;
use lumen_ir::{
    Background, BackgroundKind, Canvas, CursorStyle, DirProjectStore, FramingMode, Generator,
    Manifest, Material, MaterialKind, Payload, ProjectIr, ProjectPackage, SCHEMA_VERSION, Segment,
    SegmentAnchor, Telemetry, TimeUs, Track, TrackKind, Transcript, sha256,
};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "lumen-v02-canvas-{prefix}-{}-{id}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn create_temp_project(root: &Path) -> ProjectIr {
    let mut files = BTreeMap::new();
    let assets: [(&str, &[u8]); 4] = [
        ("media/screen-000.mp4", b"dummy-screen-bytes"),
        ("telemetry/input.jsonl", b""),
        ("telemetry/semantic.jsonl", b""),
        ("transcript/raw.json", b"{}"),
    ];
    for (rel, bytes) in assets {
        let abs = root.join(rel);
        std::fs::create_dir_all(abs.parent().expect("parent dir")).expect("mkdir asset");
        std::fs::write(&abs, bytes).expect("write asset");
        files.insert(rel.to_string(), sha256(bytes));
    }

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
            duration_us: TimeUs(10_000_000),
            origin_us: TimeUs(0),
            has_cursor_baked: Some(false),
        },
    );

    let ir = ProjectIr {
        schema_version: SCHEMA_VERSION,
        project_id: "v02-canvas-contract".into(),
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
                        source: [TimeUs(0), TimeUs(10_000_000)],
                        speed: 1.0,
                    },
                    payload: Payload::Plain,
                }],
            },
            Track {
                id: "t_zoom".into(),
                kind: TrackKind::Zoom,
                segments: Vec::new(),
            },
        ],
        cursor: CursorStyle {
            visible: true,
            smoothing: 0.35,
            size_scale: 1.0,
            click_ripple: true,
        },
        markers: Vec::new(),
    };

    let manifest = Manifest {
        schema_version: SCHEMA_VERSION,
        generator: Generator {
            name: "v02-canvas-test".into(),
            version: "0.2.0".into(),
        },
        encoder_profile: BTreeMap::new(),
        files,
    };

    std::fs::write(
        root.join("project.json"),
        serde_json::to_vec_pretty(&ir).expect("serialize project.json"),
    )
    .expect("write project.json");
    std::fs::write(
        root.join("manifest.json"),
        serde_json::to_vec_pretty(&manifest).expect("serialize manifest.json"),
    )
    .expect("write manifest.json");
    ir
}

#[test]
fn canvas_switch_zoom_and_double_undo_restore_original_fingerprint() {
    let tmp = TempDir::new("undo-roundtrip");
    let pkg_dir = tmp.path().join("demo.lumenproj");
    let initial_ir = create_temp_project(&pkg_dir);
    let initial_fp = initial_ir.project_fingerprint();

    let mut session =
        TimelineSession::open_package_persisting(&pkg_dir).expect("open persisting package");
    assert_eq!(session.ir_snapshot().project_fingerprint(), initial_fp);

    let portrait = session
        .set_canvas_layout("9:16", Some(FramingMode::SmartCrop))
        .expect("switch to 9:16 smart_crop");
    assert_eq!(portrait.ir["canvas"]["aspect"], "9:16");
    assert_eq!(portrait.ir["canvas"]["width"], 1080);
    assert_eq!(portrait.ir["canvas"]["height"], 1920);
    assert_eq!(portrait.ir["canvas"]["framing_mode"], "smart_crop");
    assert_ne!(session.ir_snapshot().project_fingerprint(), initial_fp);

    session
        .add_manual_zoom(1_000_000, 3_000_000, [0.2, 0.25, 0.4, 0.3])
        .expect("add manual zoom cue");
    let after_zoom = session.ir_snapshot();
    assert_eq!(
        after_zoom
            .track(TrackKind::Zoom)
            .map_or(0, |t| t.segments.len()),
        1
    );

    session.undo().expect("undo manual zoom");
    let restored = session.undo().expect("undo canvas layout");
    assert_eq!(restored.ir["canvas"]["aspect"], "16:9");
    assert_eq!(restored.ir["canvas"]["width"], 1920);
    assert_eq!(restored.ir["canvas"]["height"], 1080);
    assert!(restored.ir["canvas"].get("framing_mode").is_none());

    let final_ir = session.ir_snapshot();
    assert_eq!(final_ir.canvas.width, 1920);
    assert_eq!(final_ir.canvas.height, 1080);
    assert_eq!(final_ir.canvas.framing_mode, None);
    assert_eq!(final_ir.project_fingerprint(), initial_fp);

    let reopened = ProjectPackage::open_and_verify(&DirProjectStore::open(&pkg_dir))
        .expect("reopen persisted package");
    assert_eq!(reopened.project.ir.project_fingerprint(), initial_fp);
}

#[test]
fn rejects_invalid_canvas_aspect_without_mutating_session() {
    let tmp = TempDir::new("reject-aspect");
    let pkg_dir = tmp.path().join("demo.lumenproj");
    let initial_ir = create_temp_project(&pkg_dir);
    let initial_fp = initial_ir.project_fingerprint();

    let mut session =
        TimelineSession::open_package_persisting(&pkg_dir).expect("open persisting package");
    assert!(session.set_canvas_layout("4:3", None).is_err());
    assert_eq!(session.ir_snapshot().project_fingerprint(), initial_fp);
}
