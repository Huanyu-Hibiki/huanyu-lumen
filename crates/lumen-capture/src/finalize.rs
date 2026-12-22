//! Finalize, manifest generation and crash recovery (M3-1 slice ④).
//!
//! Remuxes committed segments into `media/screen-000.mp4`, sanitizes any
//! truncated trailing JSONL line left by a crash, derives clamped `t_zoom` and
//! `t_step` tracks, writes `project.json` + `manifest.json`, and self-verifies
//! through [`ProjectPackage::open_and_verify`].

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use lumen_ir::{
    Background, BackgroundKind, Canvas, CursorStyle, DirProjectStore, Generator, Manifest,
    Material, MaterialKind, Payload, ProjectIr, ProjectPackage, ProjectStore, SCHEMA_VERSION,
    Segment, SegmentAnchor, Telemetry, TimeUs, Track, TrackKind, Transcript, sha256,
};
use lumen_media::{Mp4Remuxer, RemuxReport, open_decoder};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::CaptureError;
use crate::finalize_derive::{build_step_segments, build_zoom_segments, load_clicks_and_windows};
use crate::segmented::list_committed_segments;

pub const RECORDING_DIR: &str = ".recording";
pub const SESSION_META_REL: &str = ".recording/session.json";
pub const SEGMENTS_SUBDIR: &str = ".recording/segments";
pub const GENERATOR_NAME: &str = "huanyu-lumen-capture";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionMeta {
    pub project_id: String,
    pub fps: u32,
    pub width: u32,
    pub height: u32,
    pub screen_origin_us: i64,
    pub encoder_backend: String,
}

pub struct FinalizeInput {
    pub project_root: PathBuf,
    pub project_id: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub screen_origin_us: i64,
    pub encoder_backend: String,
    pub segments: Vec<PathBuf>,
}

pub struct FinalizedPackage {
    pub root: PathBuf,
    pub manifest: Manifest,
    pub ir: ProjectIr,
    pub remux: RemuxReport,
}

/// Drops any malformed/truncated trailing line left by a hard crash.
pub fn sanitize_jsonl_file(path: &Path) -> Result<(), CaptureError> {
    if !path.exists() {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, b"")?;
        return Ok(());
    }
    let bytes = std::fs::read(path)?;
    let text = String::from_utf8_lossy(&bytes);
    let mut kept = Vec::new();
    let mut modified = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            modified = true;
            continue;
        }
        if serde_json::from_str::<Value>(trimmed).is_ok() {
            kept.push(trimmed);
        } else {
            modified = true;
        }
    }
    if modified {
        let mut out = kept.join("\n");
        if !out.is_empty() {
            out.push('\n');
        }
        let tmp = path.with_file_name(format!(
            "{}.sanitize-{}",
            path.file_name().and_then(|n| n.to_str()).unwrap_or("jsonl"),
            std::process::id()
        ));
        std::fs::write(&tmp, out.as_bytes())?;
        std::fs::rename(&tmp, path)?;
    }
    Ok(())
}

/// Keeps only segments whose first frame decodes cleanly.
pub fn filter_readable_segments(segments: &[PathBuf]) -> Vec<PathBuf> {
    segments
        .iter()
        .filter(|path| {
            open_decoder(path)
                .ok()
                .and_then(|mut dec| dec.read_sequential().ok().flatten())
                .is_some()
        })
        .cloned()
        .collect()
}

pub fn finalize_recording(
    input: &FinalizeInput,
    remuxer: &dyn Mp4Remuxer,
) -> Result<FinalizedPackage, CaptureError> {
    std::fs::create_dir_all(input.project_root.join("media"))?;
    std::fs::create_dir_all(input.project_root.join("telemetry"))?;
    let readable = filter_readable_segments(&input.segments);
    if readable.is_empty() {
        return Err(CaptureError::NoFrames(
            "no readable committed segments to finalize".into(),
        ));
    }

    let screen_rel = "media/screen-000.mp4";
    let screen_out = input.project_root.join(screen_rel);
    let remux = remuxer.concat_stream_copy(&readable, &screen_out)?;
    let duration_us = resolve_duration_us(&remux, &screen_out)?;

    let input_rel = "telemetry/input.jsonl";
    let semantic_rel = "telemetry/semantic.jsonl";
    let input_path = input.project_root.join(input_rel);
    let semantic_path = input.project_root.join(semantic_rel);
    sanitize_jsonl_file(&input_path)?;
    sanitize_jsonl_file(&semantic_path)?;

    let (clicks, window_times) = load_clicks_and_windows(&input_path, &semantic_path)?;
    let zoom_segs = build_zoom_segments(&clicks, &window_times, duration_us);
    let step_segs = build_step_segments(&clicks, duration_us);

    let mut materials = BTreeMap::new();
    materials.insert(
        "m_screen".to_owned(),
        Material {
            kind: MaterialKind::ScreenVideo,
            rel_path: screen_rel.to_owned(),
            width: Some(input.width),
            height: Some(input.height),
            sample_rate: None,
            channels: None,
            duration_us: TimeUs(duration_us),
            origin_us: TimeUs(input.screen_origin_us.max(0)),
            has_cursor_baked: Some(false),
        },
    );

    let ir = ProjectIr {
        schema_version: SCHEMA_VERSION,
        project_id: input.project_id.clone(),
        canvas: Canvas {
            width: input.width,
            height: input.height,
            fps: input.fps.max(1),
            aspect: "16:9".into(),
            background: Background {
                kind: BackgroundKind::Gradient,
                angle_deg: 135,
                stops: vec!["#131b2e".into(), "#090d17".into()],
            },
            padding_ratio: 0.06,
            corner_radius_px: 16.0,
            shadow_intensity: 0.35,
        },
        materials,
        telemetry: Telemetry {
            input: input_rel.into(),
            semantic: semantic_rel.into(),
        },
        transcript: Transcript {
            rel_path: "transcript/raw.json".into(),
            model: "none".into(),
            engine: "none".into(),
        },
        tracks: vec![
            Track {
                id: "t_main".into(),
                kind: TrackKind::MainVideo,
                segments: vec![Segment {
                    id: "s1".into(),
                    anchor: SegmentAnchor::Media {
                        material_id: "m_screen".into(),
                        source: [TimeUs(0), TimeUs(duration_us)],
                        speed: 1.0,
                    },
                    payload: Payload::Plain,
                }],
            },
            Track {
                id: "t_zoom".into(),
                kind: TrackKind::Zoom,
                segments: zoom_segs,
            },
            Track {
                id: "t_sub".into(),
                kind: TrackKind::Subtitle,
                segments: Vec::new(),
            },
            Track {
                id: "t_step".into(),
                kind: TrackKind::Step,
                segments: step_segs,
            },
        ],
        cursor: CursorStyle {
            visible: true,
            smoothing: 0.35,
            size_scale: 1.15,
            click_ripple: true,
        },
        markers: Vec::new(),
    };

    let mut store = DirProjectStore::open(&input.project_root);
    store.save(&ir)?;
    let encoder_profile = BTreeMap::from([
        ("video".into(), input.encoder_backend.clone()),
        ("gop_us".into(), "1000000".into()),
        ("screen_fps".into(), input.fps.max(1).to_string()),
        ("remuxer".into(), remux.backend.to_owned()),
        ("segments_merged".into(), remux.segments_merged.to_string()),
    ]);
    let mut files = BTreeMap::new();
    for rel in [screen_rel, input_rel, semantic_rel] {
        files.insert(rel.to_owned(), sha256(&store.read(rel)?));
    }
    let manifest = Manifest {
        schema_version: SCHEMA_VERSION,
        generator: Generator {
            name: GENERATOR_NAME.into(),
            version: env!("CARGO_PKG_VERSION").into(),
        },
        encoder_profile,
        files,
    };
    let manifest_bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|e| CaptureError::Os(format!("serialize manifest: {e}")))?;
    store.write_atomic("manifest.json", &manifest_bytes)?;
    ProjectPackage::open_and_verify(&store)?;
    let _ = std::fs::remove_dir_all(input.project_root.join(RECORDING_DIR));
    Ok(FinalizedPackage {
        root: input.project_root.clone(),
        manifest,
        ir,
        remux,
    })
}

/// Rebuilds a verified `.lumenproj` from committed segments after an abort/crash.
pub fn recover_recording(
    project_root: &Path,
    remuxer: &dyn Mp4Remuxer,
) -> Result<FinalizedPackage, CaptureError> {
    let store = DirProjectStore::open(project_root);
    let mut meta = match store.read(SESSION_META_REL) {
        Ok(bytes) => {
            serde_json::from_slice::<SessionMeta>(&bytes).unwrap_or_else(|_| default_meta())
        }
        Err(_) => default_meta(),
    };
    let segments = list_committed_segments(&project_root.join(SEGMENTS_SUBDIR))?;
    let readable = filter_readable_segments(&segments);
    if readable.is_empty() {
        return Err(CaptureError::NoFrames(
            "no recoverable committed segments found".into(),
        ));
    }
    if meta.width == 0 || meta.height == 0 {
        let dec =
            open_decoder(&readable[0]).map_err(|e| CaptureError::Os(format!("probe: {e}")))?;
        meta.width = dec.info().width;
        meta.height = dec.info().height;
    }
    finalize_recording(
        &FinalizeInput {
            project_root: project_root.to_path_buf(),
            project_id: meta.project_id,
            width: meta.width,
            height: meta.height,
            fps: meta.fps.max(1),
            screen_origin_us: meta.screen_origin_us,
            encoder_backend: meta.encoder_backend,
            segments: readable,
        },
        remuxer,
    )
}

fn default_meta() -> SessionMeta {
    SessionMeta {
        project_id: "recovered".into(),
        fps: 30,
        width: 0,
        height: 0,
        screen_origin_us: 0,
        encoder_backend: "recovered-mf".into(),
    }
}

fn resolve_duration_us(remux: &RemuxReport, screen_out: &Path) -> Result<i64, CaptureError> {
    if remux.duration_us > 0 {
        return Ok(remux.duration_us);
    }
    let from_box = std::fs::read(screen_out)
        .ok()
        .and_then(|bytes| {
            #[cfg(windows)]
            {
                lumen_media::mp4_duration_seconds(&bytes)
            }
            #[cfg(not(windows))]
            {
                let _ = bytes;
                None
            }
        })
        .map(|s| (s * 1_000_000.0).round() as i64)
        .unwrap_or(0);
    if from_box > 0 {
        return Ok(from_box);
    }
    let dur = open_decoder(screen_out)
        .map_err(|e| CaptureError::Os(format!("open remuxed mp4: {e}")))?
        .info()
        .duration_us;
    if dur <= 0 {
        return Err(CaptureError::NoFrames(
            "remuxed mp4 has zero duration".into(),
        ));
    }
    Ok(dur)
}
