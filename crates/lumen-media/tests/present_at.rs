//! Presentation policy tests (plan §3 M1-2): the engine presents the frame
//! matching the audio clock by sequential decode when close, and by GOP
//! seek when far or backwards. `present_at` is the audio-clock entry point
//! the shell's render loop calls once per vsync.
//!
//! Independent truth source: the sample manifest (screen 1920×1080@60,
//! GOP 1 s) and decoder determinism.
//!
//! Catches: presentation stuck on stale frames, seek-on-backwards-jump
//! regressions, monotonic presentation violations.
//! Misses: A/V drift at the speaker boundary (AudioClock tests + 30 s exit
//! measurement), scrub latency (engine gate tests).

#![cfg(any(windows, target_os = "macos"))]

use lumen_media::decoder::open_decoder;
use lumen_media::engine::PlaybackEngine;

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
fn present_at_advances_sequentially_near_the_clock() {
    require_sample!();
    let dec = open_decoder(sample_screen().as_ref()).expect("open sample");
    let mut engine = PlaybackEngine::new(dec);

    // One second of audio clock at 60 fps: presentation must walk forward
    // monotonically and never present a frame ahead of the clock.
    let mut last = -1_i64;
    for i in 0..60_i64 {
        let t = i * 16_667;
        let frame = engine.present_at(t).expect("present_at");
        assert!(
            frame.pts_us <= t,
            "frame {i}: pts {} ahead of clock {t}",
            frame.pts_us
        );
        assert!(
            frame.pts_us >= last,
            "frame {i}: presentation went backwards"
        );
        last = frame.pts_us;
    }
}

#[test]
fn present_at_seeks_on_big_forward_and_backwards_jumps() {
    require_sample!();
    let dec = open_decoder(sample_screen().as_ref()).expect("open sample");
    let mut engine = PlaybackEngine::new(dec);

    // Warm up near t=0, then jump 20 s forward: low-GOP contract applies
    // (frame within one GOP at-or-before the target).
    let _ = engine.present_at(16_667).expect("warmup");
    let forward = engine.present_at(20_000_000).expect("forward jump");
    assert!(
        (0..=1).contains(&((20_000_000 - forward.pts_us) / 1_000_000)),
        "forward jump landed {} from target 20s",
        forward.pts_us
    );

    // Jump backwards: must re-seek (presentation must not stay forward).
    let back = engine.present_at(500_000).expect("backwards jump");
    assert!(
        back.pts_us <= 1_000_000,
        "backwards jump landed at {}",
        back.pts_us
    );
}
