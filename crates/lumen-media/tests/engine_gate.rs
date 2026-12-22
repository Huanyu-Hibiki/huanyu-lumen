//! The M1-2 exit gate (plan §3), owner-ruled P0 semantics (2026-12-22):
//! `seek_and_render` presents the nearest available frame immediately —
//! presentation latency p95 < 33 ms over 100 random seeks — while the exact
//! frame decodes on the worker and arrives through the [`FrameHandle`].
//! Ruling context: a Media Foundation synchronous seek measures 33–38 ms on
//! this machine (four variants eliminated), so exact-frame latency is
//! deliberately asynchronous. The LRU cache contract (deterministic
//! hit/miss accounting, exact frame reuse) is unchanged.
//!
//! Catches: presentation-latency regressions, LRU accounting drift,
//! exact-frame correctness (handle arrival + determinism).
//! Misses: mid-decode cancellation (result-level preemption only, evaluated
//! at M1-3 with real drag traffic), audio (slice 3, blocked on `cpal`).

#![cfg(windows)]

use lumen_media::decoder::open_decoder;
use lumen_media::engine::{PlaybackEngine, SeekOutcome};
use std::sync::Arc;
use std::sync::atomic::AtomicI64;

fn sample_screen() -> &'static str {
    concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../.scratch/samples/lumen-sample.lumenproj/media/screen-000.mp4"
    )
}

/// P0 prefetch pipeline (slice 4): `start_playback` puts the worker into
/// self-driving decode-ahead mode against the audio clock — decode keeps a
/// small buffer ahead of the clock so the render thread NEVER waits for a
/// decode (the M1-2 exit regression: serial decode+present ≈ 24 ms > 16.7 ms
/// real time). The render thread picks the latest frame at-or-before the
/// clock from the shared queue.
#[test]
fn playback_mode_decodes_ahead_of_the_clock() {
    let dec = open_decoder(sample_screen().as_ref()).expect("open sample");
    let mut engine = PlaybackEngine::new(dec);

    // Fake audio clock the test controls (real runs pass the AudioClock's
    // position handle).
    let clock = Arc::new(AtomicI64::new(2_000_000)); // clock at 2 s
    let _queue = engine
        .start_playback(clock.clone())
        .expect("start playback");

    // Wait for the worker to decode ahead of the 2 s clock position.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    let mut reached = false;
    while std::time::Instant::now() < deadline {
        if let Some(frame) = engine.frame_at_or_before(2_000_000) {
            if frame.pts_us >= 1_000_000 {
                reached = true;
                break;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(reached, "decode-ahead never reached the 2 s clock (±1 GOP)");

    // Advancing the clock drives the decode position forward (the worker
    // re-seeks when the gap exceeds one GOP).
    clock.store(8_000_000, std::sync::atomic::Ordering::Relaxed);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut caught_up = false;
    while std::time::Instant::now() < deadline {
        if let Some(frame) = engine.frame_at_or_before(8_000_000) {
            if frame.pts_us >= 7_000_000 {
                caught_up = true;
                break;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(
        caught_up,
        "decode-ahead never caught up to the 8 s clock (±1 GOP)"
    );
}

/// Deterministic LCG so the gate is reproducible run to run.
fn seek_targets(count: usize, max_us: i64) -> Vec<i64> {
    let mut state: u64 = 42;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let t = ((state >> 33) as i64) % max_us;
        out.push(t);
    }
    out
}

#[test]
fn hundred_random_seeks_presentation_p95_under_33ms() {
    let dec = open_decoder(sample_screen().as_ref()).expect("open sample");
    let mut engine = PlaybackEngine::new(dec);
    let targets = seek_targets(100, 29_000_000);

    let mut presentation = Vec::with_capacity(targets.len());
    let mut handles = Vec::new();
    for t in &targets {
        let start = std::time::Instant::now();
        let outcome = engine.seek_and_render(*t).expect("seek_and_render");
        presentation.push(start.elapsed().as_secs_f64() * 1000.0);
        match outcome {
            SeekOutcome::Exact(frame) => {
                assert_eq!(frame.width, 1920);
            }
            SeekOutcome::Approximate { shown, handle } => {
                assert_eq!(shown.width, 1920);
                handles.push(handle);
            }
        }
    }

    presentation.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let p95 = presentation[(presentation.len() as f64 * 0.95).floor() as usize];
    assert!(
        p95 < 33.0,
        "presentation p95 {p95:.2}ms exceeds the 33ms gate (max {:.2}ms)",
        presentation[presentation.len() - 1]
    );

    // Correctness: every seek's exact frame eventually arrives at 1080p.
    for handle in handles.iter() {
        let frame = handle.take_blocking().expect("exact frame");
        assert_eq!(frame.width, 1920);
        assert_eq!(frame.height, 1080);
    }
}

#[test]
fn cache_counts_hits_and_misses_and_reuses_exact_frames() {
    let dec = open_decoder(sample_screen().as_ref()).expect("open sample");
    let mut engine = PlaybackEngine::new(dec);

    // Cold cache: the first seek blocks once for the exact frame.
    let first = engine.seek_and_render(7_000_000).expect("seek 7s");
    let SeekOutcome::Exact(exact7) = first else {
        panic!("cold-cache seek must return the exact frame");
    };
    assert_eq!(engine.stats().misses, 1);

    // Uncached target: nearest cached frame presented immediately, exact
    // frame on the handle.
    let second = engine.seek_and_render(11_000_000).expect("seek 11s");
    let SeekOutcome::Approximate { shown, handle } = second else {
        panic!("uncached seek must present approximately");
    };
    assert_eq!(shown.width, 1920);
    let exact11 = handle.take_blocking().expect("exact 11s").clone();
    assert_eq!(exact11.width, 1920);

    // Cached target again: exact hit with the same bytes as before.
    let third = engine.seek_and_render(7_000_000).expect("seek 7s again");
    let SeekOutcome::Exact(again) = third else {
        panic!("cached seek must return exact");
    };
    assert_eq!(again.y, exact7.y, "identical seek → identical frame bytes");

    let stats = engine.stats();
    assert_eq!((stats.hits, stats.misses), (1, 2), "LRU accounting");
}
