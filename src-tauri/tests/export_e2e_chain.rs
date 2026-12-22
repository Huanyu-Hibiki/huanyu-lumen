//! End-to-end M1-4 full operation chain gate:
//! split → ripple delete → manual marquee zoom → switch webcam layout →
//! export MP4 (IR-driven) + export SRT → verify Preview ≡ Export SSIM ≥ 0.995
//! on frame 0 and zoomed+webcam frame 90 (with anti-tautology check).

use huanyu_lumen_lib::export_project::{export_project, render_preview_luma_at};
use huanyu_lumen_lib::timeline_session::TimelineSession;
use lumen_media::open_decoder;
use std::path::Path;

fn sample_root() -> &'static str {
    concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../.scratch/samples/lumen-sample.lumenproj"
    )
}

fn compact_luma(path: &Path, target_index: usize, width: u32, height: u32) -> Vec<u8> {
    let mut dec = open_decoder(path).expect("open exported mp4");
    let mut last = None;
    for i in 0..=target_index {
        let frame = dec
            .read_sequential()
            .expect("decode exported frame")
            .unwrap_or_else(|| panic!("missing frame {i}"));
        if i == target_index {
            last = Some(frame);
        }
    }
    let frame = last.expect("target frame");
    assert_eq!((frame.width, frame.height), (width, height));
    let stride = frame.y_stride as usize;
    let mut out = Vec::with_capacity((width * height) as usize);
    for row in 0..height as usize {
        let start = row * stride;
        out.extend_from_slice(&frame.y[start..start + width as usize]);
    }
    out
}

fn luma_ssim(a: &[u8], b: &[u8], width: usize, height: usize) -> f64 {
    let af: Vec<f32> = a.iter().map(|&v| v as f32).collect();
    let bf: Vec<f32> = b.iter().map(|&v| v as f32).collect();
    lumen_media::ssim(&af, &bf, width, height).expect("ssim")
}

#[test]
fn full_operation_chain_preview_equals_export_ssim_ge_0_995() {
    let root = Path::new(sample_root());
    let mut session = TimelineSession::open_package(root).expect("open sample");

    // Splits create: s1 [0..1s], s1_r [1..3s], s1_r_r [3..4s], s1_r_r_r [4..30s]
    session.split(1_000_000).expect("split 1s");
    session.split(3_000_000).expect("split 3s");
    session.split(4_000_000).expect("split 4s");
    session.delete("s1_r").expect("delete [1..3s]");
    let state = session.delete("s1_r_r_r").expect("delete [4..30s]");
    assert_eq!(state.duration_us, 2_000_000, "edited timeline must be 2 s");

    // Manual marquee zoom over kept [3..4s] source range + pip_fixed camera.
    session
        .add_manual_zoom(3_000_000, 4_000_000, [0.25, 0.20, 0.45, 0.45])
        .expect("add manual zoom");
    session
        .set_camera_layout("pip_fixed")
        .expect("switch camera layout");
    let ir = session.ir_snapshot();

    let out_mp4 = std::env::temp_dir().join("lumen-export-e2e-chain.mp4");
    let _ = std::fs::remove_file(&out_mp4);
    let result = export_project(root, &ir, &out_mp4, 24_000_000).expect("export project");
    assert_eq!(result.frames, 120, "2 s @ 60 fps = 120 frames");

    let bytes = std::fs::read(&out_mp4).expect("read exported mp4");
    let dur = lumen_media::mp4_duration_seconds(&bytes).expect("mvhd duration");
    assert!(
        (dur - 2.0).abs() <= 0.1,
        "exported mvhd duration {dur}s must be ≈ 2.0s"
    );

    let pts_step_us = 1_000_000 / 60_i64;
    let w = ir.canvas.width;
    let h = ir.canvas.height;

    // Frame 0 (identity zoom + pip_fixed webcam).
    let exp_0 = compact_luma(&out_mp4, 0, w, h);
    let ref_0 = render_preview_luma_at(root, &ir, 0, true).expect("preview frame 0");
    let ssim_0 = luma_ssim(&ref_0, &exp_0, w as usize, h as usize);
    assert!(
        ssim_0 >= 0.995,
        "frame 0 preview≡export SSIM {ssim_0:.4} must be ≥ 0.995"
    );

    // Frame 60 (timeline 1.0 s -> active subtitle cue u1 with identity zoom).
    let t60 = 60 * pts_step_us;
    let exp_60 = compact_luma(&out_mp4, 60, w, h);
    let ref_60 = render_preview_luma_at(root, &ir, t60, true).expect("preview frame 60");
    let ssim_60 = luma_ssim(&ref_60, &exp_60, w as usize, h as usize);
    assert!(
        ssim_60 >= 0.995,
        "frame 60 (subtitle burn-in) preview≡export SSIM {ssim_60:.4} must be ≥ 0.995"
    );
    let plain_60 = render_preview_luma_at(root, &ir, t60, false).expect("plain frame 60");
    let band_start = (840 * w) as usize;
    let band_diff = exp_60[band_start..]
        .iter()
        .zip(&plain_60[band_start..])
        .filter(|(a, b)| (i32::from(**a) - i32::from(**b)).abs() > 15)
        .count();
    assert!(
        band_diff > 2_000,
        "subtitle burn-in pixels must appear in exported frame 60 bottom band (diff={band_diff})"
    );

    // Frame 90 (timeline 1.49994 s -> post-ripple-delete source ~3.5 s + manual zoom + pip_fixed).
    let t90 = 90 * pts_step_us;
    let exp_90 = compact_luma(&out_mp4, 90, w, h);
    let ref_90 = render_preview_luma_at(root, &ir, t90, true).expect("preview frame 90");
    let ssim_90 = luma_ssim(&ref_90, &exp_90, w as usize, h as usize);
    assert!(
        ssim_90 >= 0.995,
        "frame 90 (zoom+webcam) preview≡export SSIM {ssim_90:.4} must be ≥ 0.995"
    );

    // Anti-tautology: disabling edits at frame 90 must differ sharply.
    let plain_90 = render_preview_luma_at(root, &ir, t90, false).expect("plain frame 90");
    let diff_ssim = luma_ssim(&plain_90, &exp_90, w as usize, h as usize);
    assert!(
        diff_ssim < 0.95,
        "exported frame 90 must visibly differ from unedited frame (SSIM {diff_ssim:.4} should be < 0.95)"
    );

    // SRT projection + clamping to exported 2 s timeline duration.
    let srt = lumen_ir::export_srt(&ir);
    assert!(
        srt.contains("00:00:00,800 --> 00:00:02,000"),
        "expected clamped u1 timestamp in SRT:\n{srt}"
    );
    assert!(
        srt.contains("大家好，欢迎来到Lumen教程"),
        "expected u1 text in SRT:\n{srt}"
    );
    assert!(
        !srt.contains("Deploy"),
        "cues past 2 s must be omitted from SRT:\n{srt}"
    );
}

#[test]
fn empty_main_track_export_errors_without_leaving_corrupt_mp4() {
    let root = Path::new(sample_root());
    let mut session = TimelineSession::open_package(root).expect("open sample");
    session.delete("s1").expect("delete sole main segment");
    let ir = session.ir_snapshot();
    let out_mp4 = std::env::temp_dir().join("lumen-export-empty-track.mp4");
    let _ = std::fs::remove_file(&out_mp4);
    assert!(
        export_project(root, &ir, &out_mp4, 24_000_000).is_err(),
        "exporting empty main_video track must return Err"
    );
    assert!(
        !out_mp4.exists(),
        "failed empty export must not leave a corrupt MP4 on disk"
    );
}
