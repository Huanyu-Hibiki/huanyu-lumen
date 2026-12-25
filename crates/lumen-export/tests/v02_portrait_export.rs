//! End-to-end portrait (`1080x1920`, `9:16` `SmartCrop` + `split_top`) and square
//! (`1080x1080`, `1:1` `SmartCrop`) hardware export tests for v0.2 slice V2-3.
//!
//! Synthesizes self-contained MP4 fixtures via `open_video_encoder_for` (no
//! external `.scratch/samples` dependency) and asserts:
//! - decoded MP4 dimensions match `1080x1920` / `1080x1080`;
//! - `split_top` puts webcam pixels in top 35% and screen pixels in bottom 65%;
//! - `render_frame_rgba_at` preview ≡ exported frame (`SSIM >= 0.995`).

#![cfg(any(windows, target_os = "macos"))]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use lumen_export::export_project::{export_project, render_frame_rgba_at};
use lumen_ir::{
    Background, BackgroundKind, Canvas, CursorStyle, FramingMode, Material, MaterialKind, Payload,
    ProjectIr, Segment, SegmentAnchor, Telemetry, TimeUs, Track, TrackKind, Transcript,
};
use lumen_media::color::rgba_to_nv12;
use lumen_media::{EncoderConfig, open_decoder, open_video_encoder_for, ssim};

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lumen-v02-export-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("media")).expect("create media dir");
    std::fs::create_dir_all(dir.join("telemetry")).expect("create telemetry dir");
    std::fs::write(dir.join("telemetry/input.jsonl"), "").expect("write input.jsonl");
    dir
}

fn write_solid_mp4(path: &Path, width: u32, height: u32, y_val: u8, cb: u8, cr: u8, frames: u32) {
    let cfg = EncoderConfig {
        width,
        height,
        fps: 60,
        bitrate_bps: 2_000_000,
    };
    let mut enc = open_video_encoder_for(path, cfg, None, false).expect("open synth encoder");
    let y_len = (width * height) as usize;
    let mut nv12 = vec![0_u8; y_len + y_len / 2];
    nv12[..y_len].fill(y_val);
    for px in nv12[y_len..].chunks_exact_mut(2) {
        px[0] = cb;
        px[1] = cr;
    }
    for i in 0..frames {
        enc.write_frame((i64::from(i) * 1_000_000) / 60, &nv12)
            .expect("write synth frame");
    }
    enc.finalize().expect("finalize synth mp4");
}

fn make_ir(
    aspect: &str,
    width: u32,
    height: u32,
    framing: FramingMode,
    with_split_camera: bool,
) -> ProjectIr {
    let duration_us = 100_000_i64; // 6 frames @ 60 fps
    let mut materials = BTreeMap::new();
    materials.insert(
        "m_screen".into(),
        Material {
            kind: MaterialKind::ScreenVideo,
            rel_path: "media/screen.mp4".into(),
            duration_us: TimeUs(duration_us),
            origin_us: TimeUs(0),
            width: Some(320),
            height: Some(180),
            sample_rate: None,
            channels: None,
            has_cursor_baked: Some(false),
        },
    );
    let mut tracks = vec![Track {
        id: "t_main".into(),
        kind: TrackKind::MainVideo,
        segments: vec![Segment {
            id: "s_main".into(),
            anchor: SegmentAnchor::Media {
                material_id: "m_screen".into(),
                source: [TimeUs(0), TimeUs(duration_us)],
                speed: 1.0,
            },
            payload: Payload::Plain,
        }],
    }];
    if with_split_camera {
        materials.insert(
            "m_cam".into(),
            Material {
                kind: MaterialKind::CameraVideo,
                rel_path: "media/camera.mp4".into(),
                duration_us: TimeUs(duration_us),
                origin_us: TimeUs(0),
                width: Some(320),
                height: Some(180),
                sample_rate: None,
                channels: None,
                has_cursor_baked: None,
            },
        );
        tracks.push(Track {
            id: "t_cam".into(),
            kind: TrackKind::Camera,
            segments: vec![Segment {
                id: "s_cam".into(),
                anchor: SegmentAnchor::Media {
                    material_id: "m_cam".into(),
                    source: [TimeUs(0), TimeUs(duration_us)],
                    speed: 1.0,
                },
                payload: Payload::Camera {
                    layout: "split_top".into(),
                    shape: "rounded".into(),
                    mirror: false,
                    size: 0.25,
                    margin: 0.035,
                    cutout: false,
                },
            }],
        });
    }
    ProjectIr {
        schema_version: 2,
        project_id: "proj_v02_export".into(),
        canvas: Canvas {
            width,
            height,
            fps: 60,
            aspect: aspect.into(),
            background: Background {
                kind: BackgroundKind::Gradient,
                angle_deg: 180,
                stops: vec!["#131b2e".into(), "#090d17".into()],
            },
            padding_ratio: 0.0,
            corner_radius_px: 0.0,
            shadow_intensity: 0.0,
            framing_mode: Some(framing),
        },
        telemetry: Telemetry {
            input: "telemetry/input.jsonl".into(),
            semantic: "telemetry/semantic.jsonl".into(),
        },
        transcript: Transcript {
            rel_path: "transcript/words.json".into(),
            model: "none".into(),
            engine: "none".into(),
        },
        cursor: CursorStyle {
            visible: false,
            smoothing: 0.0,
            size_scale: 1.0,
            click_ripple: false,
        },
        markers: Vec::new(),
        materials,
        tracks,
    }
}

fn decode_frame0_luma_and_dims(path: &Path) -> (u32, u32, Vec<u8>) {
    let mut dec = open_decoder(path).expect("open exported mp4");
    let frame = dec
        .read_sequential()
        .expect("decode frame 0")
        .expect("non-empty mp4");
    let (w, h) = (frame.width, frame.height);
    let mut compact = Vec::with_capacity((w * h) as usize);
    for row in 0..h as usize {
        let start = row * frame.y_stride as usize;
        compact.extend_from_slice(&frame.y[start..start + w as usize]);
    }
    (w, h, compact)
}

fn preview_frame0_luma(dir: &Path, ir: &ProjectIr) -> (Vec<u8>, Vec<u8>) {
    let (w, h) = (ir.canvas.width as usize, ir.canvas.height as usize);
    let rgba = render_frame_rgba_at(dir, ir, 0, true).expect("render preview frame 0");
    let nv12 = rgba_to_nv12(&rgba, w, h);
    (rgba, nv12[..(w * h)].to_vec())
}

fn px(rgba: &[u8], w: u32, x: u32, y: u32) -> [u8; 3] {
    let i = ((y * w + x) * 4) as usize;
    [rgba[i], rgba[i + 1], rgba[i + 2]]
}

#[test]
fn export_portrait_9_16_split_top_1080x1920_matches_preview() {
    let dir = temp_dir("9x16");
    // Screen: warm orange (Y=128, Cb=80, Cr=176 -> ~[216, 115, 29]).
    write_solid_mp4(&dir.join("media/screen.mp4"), 320, 180, 128, 80, 176, 6);
    // Camera: cool blue (Y=128, Cb=184, Cr=88 -> ~[10, 158, 246]).
    write_solid_mp4(&dir.join("media/camera.mp4"), 320, 180, 128, 184, 88, 6);

    let ir = make_ir("9:16", 1080, 1920, FramingMode::SmartCrop, true);
    let out = dir.join("portrait.mp4");
    let res = export_project(&dir, &ir, &out, 6_000_000).expect("export 1080x1920");
    assert!(res.frames >= 1);

    let (dw, dh, exp_y) = decode_frame0_luma_and_dims(&out);
    assert_eq!((dw, dh), (1080, 1920), "decoded MP4 must be 1080x1920");

    let (prev_rgba, prev_y) = preview_frame0_luma(&dir, &ir);
    // Top 35% (y=300 < 672) must be webcam blue (B > R + 80).
    let top = px(&prev_rgba, 1080, 540, 300);
    assert!(
        top[2] > top[0].saturating_add(80),
        "top 35% must render webcam blue, got {top:?}"
    );
    // Bottom 65% (y=1200 > 672) must be main screen orange (R > B + 80).
    let bot = px(&prev_rgba, 1080, 540, 1200);
    assert!(
        bot[0] > bot[2].saturating_add(80),
        "bottom 65% must render screen orange, got {bot:?}"
    );

    let rf: Vec<f32> = prev_y.iter().map(|&b| f32::from(b)).collect();
    let ef: Vec<f32> = exp_y.iter().map(|&b| f32::from(b)).collect();
    let score = ssim(&rf, &ef, 1080, 1920).expect("ssim");
    assert!(
        score >= 0.995,
        "9:16 preview vs exported MP4 SSIM {score:.5} < 0.995 (res.ssim_frame0={:.5})",
        res.ssim_frame0
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn export_square_1_1_smart_crop_1080x1080_matches_preview() {
    let dir = temp_dir("1x1");
    write_solid_mp4(&dir.join("media/screen.mp4"), 320, 180, 128, 80, 176, 6);

    let ir = make_ir("1:1", 1080, 1080, FramingMode::SmartCrop, false);
    let out = dir.join("square.mp4");
    let res = export_project(&dir, &ir, &out, 6_000_000).expect("export 1080x1080");
    assert!(res.frames >= 1);

    let (dw, dh, exp_y) = decode_frame0_luma_and_dims(&out);
    assert_eq!((dw, dh), (1080, 1080), "decoded MP4 must be 1080x1080");

    let (prev_rgba, prev_y) = preview_frame0_luma(&dir, &ir);
    // Corner (0, 0) must stay warm orange — guards MF decoder UV-offset padding bug on 320x180.
    let top_left = px(&prev_rgba, 1080, 0, 0);
    assert!(
        top_left[0] > top_left[1].saturating_add(60),
        "1:1 top-left corner must stay orange (no green UV-offset artifact), got {top_left:?}"
    );
    let rf: Vec<f32> = prev_y.iter().map(|&b| f32::from(b)).collect();
    let ef: Vec<f32> = exp_y.iter().map(|&b| f32::from(b)).collect();
    let score = ssim(&rf, &ef, 1080, 1080).expect("ssim");
    assert!(
        score >= 0.995,
        "1:1 preview vs exported MP4 SSIM {score:.5} < 0.995 (res.ssim_frame0={:.5})",
        res.ssim_frame0
    );

    let _ = std::fs::remove_dir_all(&dir);
}
