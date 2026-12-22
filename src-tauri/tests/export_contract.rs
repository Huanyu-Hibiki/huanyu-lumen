//! Export contract (M1-4 slice 1): same-source hardware export — decode the
//! sample video, compose through the shared FrameComposer (identity zoom),
//! encode via Media Foundation H.264, and verify duration + SSIM of the
//! exported first frame against the composer reference luma.
//!
//! Independent truth sources: the sample manifest (source dims/fps) and the
//! SSIM metric itself (unit-tested in lumen-media). SSIM compares the
//! exported MP4's decoded luma against the NV12 luma the encoder consumed
//! (composed reference), both derived from the same composer render.
//!
//! Catches: export pipeline assembly (decode → compose → RGBA→NV12 →
//! encode) breakage, duration/pts drift, colourspace flips (BT.709 vs 601
//! shows as chroma-luma shifts, SSIM catches gross errors).
//! Misses: perceptual quality beyond structural similarity, audio export
//! (slice 2), GIF/SRT extras (slice 2+).

use huanyu_lumen_lib::export_service::{ExportConfig, ExportResult, export_segment};

fn sample_screen() -> &'static str {
    concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../.scratch/samples/lumen-sample.lumenproj/media/screen-000.mp4"
    )
}

#[test]
fn exports_one_second_with_duration_and_ssim_gates() {
    let out = std::env::temp_dir().join("lumen-export-contract.mp4");
    let _ = std::fs::remove_file(&out);

    let result: ExportResult = export_segment(
        sample_screen().as_ref(),
        &out,
        ExportConfig {
            seconds: 1,
            width: 1920,
            height: 1080,
            bitrate_bps: 24_000_000,
        },
    )
    .expect("export one second");

    assert_eq!(result.frames, 60, "1 s @ 60 fps");
    // pts step 16666 µs × 60 = 999 960 µs — one frame period short of 1 s
    // (integer division rounding); the container truth is within 0.1 s.
    assert!(
        (result.duration_us - 1_000_000).abs() <= 16_667,
        "duration {}µs within one frame period of 1s",
        result.duration_us
    );
    assert!(out.exists(), "MP4 written");
    assert!(
        result.ssim_frame0 >= 0.995,
        "export SSIM {:.4} must be ≥ 0.995 vs composer reference",
        result.ssim_frame0
    );

    // Container truth: mvhd duration ≈ 1 s.
    let bytes = std::fs::read(&out).expect("read exported mp4");
    let dur = lumen_media::mp4_duration_seconds(&bytes).expect("mvhd");
    assert!((dur - 1.0).abs() <= 0.1, "mvhd duration {dur}s ≈ 1s");
}
