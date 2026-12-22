//! `AudioClock` — the master playback clock (plan §3 M1-2: cpal output
//! callback advances the single `timeline_us`; the video pipeline pulls
//! frames against it). Decision: audio is the master, video follows.
//!
//! Gate (plan): 30 s continuous playback A/V error < 16 ms — the full
//! duration runs in the M1-2 exit measurement (diag protocol); unit gates
//! here pin monotonicity and real-time rate on the actual output device
//! (same environment-fixture discipline as the GPU golden tests).
//!
//! Catches: clock not advancing, clock running at the wrong rate,
//! position conversions (samples ↔ µs).
//! Misses: real speaker output quality, DAC latency, device hotplug.

#![cfg(windows)]

use lumen_media::audio::AudioClock;
use std::sync::{Arc, Mutex};

#[test]
fn audio_clock_advances_monotonically_at_realtime_rate() {
    let samples = Arc::new(Mutex::new(vec![0.0_f32; 48_000 * 3])); // 3 s silence
    let clock = AudioClock::start(samples, 48_000, true).expect("default output device");

    std::thread::sleep(std::time::Duration::from_millis(200));
    // Pre-roll: wait for the device to actually start consuming samples —
    // `play()` to first-callback latency would otherwise sit inside the
    // first measured window and read as rate drift.
    let preroll_deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while clock.position_us() < 100_000 {
        assert!(
            std::time::Instant::now() < preroll_deadline,
            "clock never started (position {} at deadline)",
            clock.position_us()
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }

    let p1 = clock.position_us();
    std::thread::sleep(std::time::Duration::from_millis(500));
    let p2 = clock.position_us();
    std::thread::sleep(std::time::Duration::from_millis(500));
    let p3 = clock.position_us();

    assert!(p2 > p1, "clock must advance monotonically ({p1} → {p2})");
    assert!(p3 > p2, "clock must advance monotonically ({p2} → {p3})");

    // Real-time rate: each 500 ms window advances ≈ 500 000 µs, within the
    // A/V gate tolerance (16 ms).
    let window_a = (p2 - p1 - 500_000).abs();
    let window_b = (p3 - p2 - 500_000).abs();
    assert!(window_a <= 16_000, "rate drift {window_a}µs in window A");
    assert!(window_b <= 16_000, "rate drift {window_b}µs in window B");

    // Position never exceeds the played material length (3 s).
    std::thread::sleep(std::time::Duration::from_millis(2400));
    assert!(clock.position_us() <= 3_000_000, "clock saturates at EOF");
}
