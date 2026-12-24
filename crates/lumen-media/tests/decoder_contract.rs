//! Contract tests for the `FrameDecoder` seam against the real standard
//! sample package (`cargo run --release -p xtask -- sample gen`).
//!
//! Independent truth sources: the package manifest (screen 1920×1080@60,
//! 30 s, MF H.264 baseline, GOP 1 s — decision T11) and the determinism of
//! Media Foundation decoding for identical inputs. MF may land on the
//! keyframe at-or-before the seek target, so the contract bounds the landing
//! by one GOP instead of demanding exact timestamps.
//!
//! Catches: MF SourceReader assembly regressions, NV12 plane/stride bugs,
//! seek non-determinism, monotonicity violations.
//! Misses: encode↔decode colour fidelity (SSIM, M1-4 export gates), audio
//! (slice 3, blocked on network for `cpal`).

#![cfg(any(windows, target_os = "macos"))]

use lumen_media::decoder::{FrameDecoder, open_decoder};

fn sample_screen() -> &'static str {
    concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../.scratch/samples/lumen-sample.lumenproj/media/screen-000.mp4"
    )
}

/// The standard sample package is generated locally (`cargo run -p xtask -- sample gen`);
/// without it these checks skip instead of failing the gate.
macro_rules! require_sample {
    () => {
        if !std::path::Path::new(sample_screen()).is_file() {
            eprintln!(
                "[skip] {}: sample package missing at {}",
                module_path!(),
                sample_screen()
            );
            return;
        }
    };
}

#[test]
fn decoder_opens_sample_and_reports_manifest_truth() {
    require_sample!();
    let dec = open_decoder(sample_screen().as_ref()).expect("open screen-000.mp4");
    let info = dec.info();
    assert_eq!(info.width, 1920, "manifest: screen material width");
    assert_eq!(info.height, 1080, "manifest: screen material height");
    let drift = (info.duration_us - 30_000_000).abs();
    let dur = info.duration_us;
    assert!(drift <= 1_000_000, "duration {dur} within 1s of 30s");
}

#[test]
fn seek_is_deterministic_and_lands_within_one_gop() {
    require_sample!();
    let mut dec = open_decoder(sample_screen().as_ref()).expect("open");
    let a = dec.seek_and_read(5_000_000).expect("seek 5s (a)");
    let b = dec.seek_and_read(5_000_000).expect("seek 5s (b)");
    assert_eq!(a, b, "identical seek → identical frame bytes");
    assert_eq!(a.width, 1920);
    assert_eq!(a.height, 1080);
    // NV12 plane shape: luma plane covers stride × h (stride ≥ w); chroma
    // plane covers uv_stride × h/2 (stride ≥ w/2). The buffer may exceed the
    // strict minimum (decoder padding), never undercut it.
    assert!(a.y_stride >= 1920, "y stride {}", a.y_stride);
    assert!(a.y.len() >= (a.y_stride as usize) * (a.height as usize));
    assert!(a.uv_stride >= 960, "uv stride {}", a.uv_stride);
    assert!(a.uv.len() >= (a.uv_stride as usize) * (a.height as usize / 2));
    // Low-GOP contract (decision T11): within one second of the target.
    let drift = a.pts_us - 5_000_000;
    assert!(
        (-1_000_000..=500_000).contains(&drift),
        "pts {} not within [-1 GOP, +half GOP] of 5s",
        a.pts_us
    );
}

#[test]
fn sequential_read_is_monotonic() {
    require_sample!();
    let mut dec = open_decoder(sample_screen().as_ref()).expect("open");
    let mut last: Option<i64> = None;
    for i in 0..120 {
        let frame = dec
            .read_sequential()
            .expect("read")
            .expect("frame in 2s window");
        assert_eq!(frame.width, 1920);
        if let Some(prev) = last {
            assert!(
                frame.pts_us > prev,
                "frame {i}: pts {} not > {prev}",
                frame.pts_us
            );
        }
        last = Some(frame.pts_us);
    }
}
