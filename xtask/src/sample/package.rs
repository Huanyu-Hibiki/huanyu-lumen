//! Assembles the sample into a verified `.lumenproj` (plan M0-3).
//!
//! Every file lands through [`lumen_ir::DirProjectStore`] (atomic writes); the encoder
//! factory is injected so tests can run without Media Foundation. The generator always
//! describes the full 30s screenplay in `project.json`, even when only a short prefix of
//! frames is encoded (tests), and it ends by verifying its own output.

use std::collections::BTreeMap;
use std::path::Path;

use lumen_ir::{
    AnchorKind, Canvas, CursorStyle, DirProjectStore, FrameState, Generator, Manifest, Material,
    MaterialKind, Payload, ProjectIr, ProjectPackage, ProjectStore, SCHEMA_VERSION, Segment,
    SegmentAnchor, SourceAnchor, Telemetry, TimeUs, Track, TrackKind, Transcript, ZoomOrigin,
    cluster_clicks, compute_semantic_zoom, derive_steps,
};
use lumen_media::{EncoderConfig, VideoEncoder, color::rgb_to_nv12};

use crate::sample::script::{self, CAMERA_FPS, CANVAS, DURATION_US, FPS, MIC_SAMPLE_RATE};
use crate::sample::{audio, render, script_io};

/// Creates the encoder for one media file at `path`.
pub type EncoderFactory<'a> = &'a dyn Fn(&Path, EncoderConfig) -> Box<dyn VideoEncoder>;

/// Frame counts of the complete sample: every frame of the 30s screenplay.
pub fn full_frame_counts() -> (u32, u32) {
    let seconds = u32::try_from(DURATION_US / 1_000_000).expect("duration fits");
    (FPS * seconds, CAMERA_FPS * seconds)
}

/// Read-only inputs of the sample package, in manifest order.
const READ_ONLY: [&str; 6] = [
    "media/screen-000.mp4",
    "media/camera.mp4",
    "media/mic.wav",
    "telemetry/input.jsonl",
    "telemetry/semantic.jsonl",
    "transcript/raw.json",
];

pub const PROJECT_ID: &str = "sample-30s-1080p60-v1";
pub const GENERATOR_NAME: &str = "huanyu-lumen-xtask";

#[derive(Debug, thiserror::Error)]
pub enum SampleError {
    #[error("encoder: {0}")]
    Encoder(#[from] lumen_media::EncoderError),
    #[error("package: {0}")]
    Package(#[from] lumen_ir::PackageError),
    #[error("store: {0}")]
    Store(#[from] lumen_ir::StoreError),
    #[error("manifest cannot be serialized: {0}")]
    Serialize(#[from] serde_json::Error),
}

/// Presentation time of frame `index` at `fps`, in whole microseconds.
fn frame_time_us(index: u32, fps: u32) -> i64 {
    i64::from(index) * 1_000_000 / i64::from(fps)
}

/// Encodes `frames` frames of `render` into `rel_path`.
fn encode_track(
    store: &mut DirProjectStore,
    rel_path: &str,
    config: EncoderConfig,
    frames: u32,
    render: fn(i64) -> render::RgbFrame,
    make: EncoderFactory<'_>,
) -> Result<(), SampleError> {
    let path = store.root().join(rel_path);
    let mut encoder = make(&path, config);
    for index in 0..frames {
        let rgb = render(frame_time_us(index, config.fps));
        let nv12 = rgb_to_nv12(&rgb.pixels, rgb.width as usize, rgb.height as usize);
        encoder.write_frame(frame_time_us(index, config.fps), &nv12)?;
    }
    encoder.finalize()?;
    if !path.exists() {
        // Encoders that do not write files themselves (test doubles) still get a file so
        // the manifest can hash something and the package verifies.
        store.write_atomic(rel_path, b"null-encoder placeholder\n")?;
    }
    Ok(())
}

/// The zoom track: one cue per click cluster, planned by the product's own planner.
/// The click 200ms after a page switch is suppressed by L3 and yields no cue.
fn zoom_segments() -> Vec<Segment> {
    let clicks = script::click_events();
    let mut segments = Vec::new();
    for cluster in cluster_clicks(&clicks) {
        let first = &clicks[cluster[0]];
        let frame = FrameState {
            window_changed: script::window_changed_within_300ms(first.sample.source_us.0),
            frame_diff_ratio: 0.0,
        };
        if let lumen_ir::ZoomPlan::Cue {
            rect,
            scale,
            source,
            easing_in_us,
            easing_out_us,
            ..
        } = compute_semantic_zoom(first.sample, "m_screen", &first.probe, &frame, &[])
        {
            segments.push(Segment {
                id: format!("z{}", segments.len() + 1),
                anchor: SegmentAnchor::Derived {
                    anchor: SourceAnchor {
                        kind: AnchorKind::Source,
                        material_id: "m_screen".into(),
                        source,
                    },
                },
                payload: Payload::Zoom {
                    rect: [rect.x, rect.y, rect.w, rect.h],
                    scale,
                    easing_in_us,
                    easing_out_us,
                    origin: ZoomOrigin::SemanticAuto,
                },
            });
        }
    }
    segments
}

/// `project.json` of the sample: the screenplay as a complete, unedited recording.
pub fn build_ir() -> ProjectIr {
    let material = |kind: MaterialKind,
                    rel_path: &str,
                    video: Option<(u32, u32)>,
                    audio: Option<(u32, u32)>,
                    cursor: Option<bool>| Material {
        kind,
        rel_path: rel_path.into(),
        width: video.map(|(w, _)| w),
        height: video.map(|(_, h)| h),
        sample_rate: audio.map(|(r, _)| r),
        channels: audio.map(|(_, c)| c),
        duration_us: TimeUs(DURATION_US),
        origin_us: TimeUs(0),
        has_cursor_baked: cursor,
    };
    let mut materials = BTreeMap::new();
    materials.insert(
        "m_screen".to_owned(),
        material(
            MaterialKind::ScreenVideo,
            "media/screen-000.mp4",
            Some(CANVAS),
            None,
            Some(false),
        ),
    );
    materials.insert(
        "m_camera".to_owned(),
        material(
            MaterialKind::CameraVideo,
            "media/camera.mp4",
            Some(CANVAS),
            None,
            None,
        ),
    );
    materials.insert(
        "m_mic".to_owned(),
        material(
            MaterialKind::MicAudio,
            "media/mic.wav",
            None,
            Some((MIC_SAMPLE_RATE, 1)),
            None,
        ),
    );

    let media = |id: &str, material_id: &str, payload: Payload| Segment {
        id: id.into(),
        anchor: SegmentAnchor::Media {
            material_id: material_id.into(),
            source: [TimeUs(0), TimeUs(DURATION_US)],
            speed: 1.0,
        },
        payload,
    };
    let track = |id: &str, kind: TrackKind, segments: Vec<Segment>| Track {
        id: id.into(),
        kind,
        segments,
    };

    ProjectIr {
        schema_version: SCHEMA_VERSION,
        project_id: PROJECT_ID.into(),
        canvas: Canvas {
            width: CANVAS.0,
            height: CANVAS.1,
            fps: FPS,
            aspect: "16:9".into(),
            background: lumen_ir::Background {
                kind: lumen_ir::BackgroundKind::Gradient,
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
            track(
                "t_main",
                TrackKind::MainVideo,
                vec![media("s1", "m_screen", Payload::Plain)],
            ),
            track(
                "t_camera",
                TrackKind::Camera,
                vec![media(
                    "c1",
                    "m_camera",
                    Payload::Camera {
                        layout: "pip_auto_avoid".into(),
                        shape: "rounded".into(),
                        mirror: false,
                        size: 0.20,
                        margin: 0.03,
                        cutout: false,
                    },
                )],
            ),
            track(
                "t_audio_mic",
                TrackKind::Audio,
                vec![media(
                    "a1",
                    "m_mic",
                    Payload::Audio {
                        gain_db: 0.0,
                        muted: false,
                    },
                )],
            ),
            track("t_zoom", TrackKind::Zoom, zoom_segments()),
            track("t_sub", TrackKind::Subtitle, script_io::subtitle_segments()),
            track(
                "t_step",
                TrackKind::Step,
                derive_steps("m_screen", &script::click_events()),
            ),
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

/// Writes the whole sample package under `out_dir` and verifies it. `video_label`
/// names the encoder the factory provides (recorded in the manifest); `screen_frames`
/// and `camera_frames` exist so tests can encode a short prefix instead of the full 30s.
pub fn generate(
    out_dir: &Path,
    screen_frames: u32,
    camera_frames: u32,
    make: EncoderFactory<'_>,
    video_label: &str,
) -> Result<Manifest, SampleError> {
    let mut store = DirProjectStore::open(out_dir);
    store.write_atomic("telemetry/input.jsonl", script_io::input_jsonl().as_bytes())?;
    store.write_atomic(
        "telemetry/semantic.jsonl",
        script_io::semantic_jsonl().as_bytes(),
    )?;
    store.write_atomic(
        "transcript/raw.json",
        script_io::transcript_json().as_bytes(),
    )?;
    store.write_atomic(
        "media/mic.wav",
        &audio::wav_bytes(&audio::synthesize_mic(), MIC_SAMPLE_RATE),
    )?;

    encode_track(
        &mut store,
        "media/screen-000.mp4",
        EncoderConfig {
            width: CANVAS.0,
            height: CANVAS.1,
            fps: FPS,
            bitrate_bps: 8_000_000,
        },
        screen_frames,
        render::render_screen,
        make,
    )?;
    encode_track(
        &mut store,
        "media/camera.mp4",
        EncoderConfig {
            width: CANVAS.0,
            height: CANVAS.1,
            fps: CAMERA_FPS,
            bitrate_bps: 4_000_000,
        },
        camera_frames,
        render::render_camera,
        make,
    )?;

    store.save(&build_ir())?;

    let encoder_profile: BTreeMap<String, String> = [
        ("video".to_owned(), video_label.to_owned()),
        ("gop_us".to_owned(), "1000000".to_owned()),
        ("screen_fps".to_owned(), FPS.to_string()),
        ("camera_fps".to_owned(), CAMERA_FPS.to_string()),
        ("audio".to_owned(), "pcm-s16le-48000-mono".to_owned()),
    ]
    .into_iter()
    .collect();
    let manifest = Manifest {
        schema_version: SCHEMA_VERSION,
        generator: Generator {
            name: GENERATOR_NAME.into(),
            version: env!("CARGO_PKG_VERSION").into(),
        },
        encoder_profile,
        files: READ_ONLY
            .iter()
            .map(|path| Ok(((*path).to_owned(), lumen_ir::sha256(&store.read(path)?))))
            .collect::<Result<BTreeMap<_, _>, lumen_ir::StoreError>>()?,
    };
    store.write_atomic("manifest.json", &serde_json::to_vec_pretty(&manifest)?)?;

    ProjectPackage::open_and_verify(&store)?;
    Ok(manifest)
}
