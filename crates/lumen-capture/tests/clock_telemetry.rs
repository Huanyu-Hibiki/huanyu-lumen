//! QPC clock + telemetry serialization contracts (M3-1 slice 1). The recorder's
//! read-only inputs must match the xtask sample schema byte-for-byte in shape,
//! so `context_fingerprint`, the calibrator and the step derivation all accept
//! real recordings without special cases.

use lumen_capture::{QpcClock, ScreenMap, TelemetryEvent, telemetry_line};

#[test]
fn qpc_clock_is_monotonic_and_microsecond_scaled() {
    let clock = QpcClock::new();
    let mut prev = clock.now_us();
    for _ in 0..1000 {
        let now = clock.now_us();
        assert!(now >= prev, "QPC must never go backwards");
        prev = now;
    }
    // ~2ms of sleeps must produce >= ~1ms of clock time.
    let start = clock.now_us();
    std::thread::sleep(std::time::Duration::from_millis(2));
    let elapsed = clock.now_us() - start;
    assert!(
        elapsed >= 1000,
        "2ms wall sleep must be >= 1000µs, got {elapsed}"
    );
    assert!(
        elapsed < 1_000_000,
        "2ms wall sleep must not be ~1s, got {elapsed}"
    );
}

#[test]
fn session_origin_anchors_recorded_time_at_zero() {
    let clock = QpcClock::new();
    let session = clock.recording_origin();
    std::thread::sleep(std::time::Duration::from_millis(3));
    let t = clock.since_us(&session);
    assert!(t >= 2000, "3ms after origin must read >= ~2000µs, got {t}");
    let first = clock.since_us(&session);
    let second = clock.since_us(&session);
    assert!(second >= first, "session time must be monotonic");
}

#[test]
fn screen_map_normalizes_physical_pixels_into_unit_square() {
    // A 2560×1440 primary monitor at (0,0), like the E1 test machine.
    let map = ScreenMap::new(0, 0, 2560, 1440);
    let p = map.normalize(1280, 720);
    assert!((p.0 - 0.5).abs() < 1e-6 && (p.1 - 0.5).abs() < 1e-6);
    let corner = map.normalize(0, 0);
    assert_eq!(corner, (0.0, 0.0));
    let far = map.normalize(2559, 1439);
    assert!(far.0 > 0.999 && far.1 > 0.999);
    // Off-monitor input (multi-monitor desktops) clamps into the capture rect.
    let outside = map.normalize(5000, -100);
    assert_eq!(outside, (1.0, 0.0));
}

#[test]
fn telemetry_lines_match_the_sample_schema() {
    let map = ScreenMap::new(0, 0, 2560, 1440);
    let (u, v) = map.normalize(1280, 720);
    let cases: Vec<(TelemetryEvent, &str)> = vec![
        (
            // The sample generator widens f32 through serde_json::Value, so the
            // byte contract for 0.05f32 is the f64-shortest form below.
            TelemetryEvent::Move {
                t_us: 16_666,
                u: 0.05,
                v: 0.05,
            },
            r#"{"kind":"move","t_us":16666,"u":0.05000000074505806,"v":0.05000000074505806}"#,
        ),
        (
            TelemetryEvent::Down {
                t_us: 2_500_000,
                button: "left".into(),
                u,
                v,
            },
            r#"{"button":"left","kind":"down","t_us":2500000,"u":0.5,"v":0.5}"#,
        ),
        (
            TelemetryEvent::Up {
                t_us: 2_620_000,
                button: "left".into(),
                u,
                v,
            },
            r#"{"button":"left","kind":"up","t_us":2620000,"u":0.5,"v":0.5}"#,
        ),
        (
            TelemetryEvent::Window {
                t_us: 5_000_000,
                name: "Notepad".into(),
                page: 1,
            },
            r#"{"kind":"window","name":"Notepad","page":1,"t_us":5000000}"#,
        ),
    ];
    for (event, expected) in cases {
        let line = telemetry_line(&event);
        let parsed: serde_json::Value = serde_json::from_str(&line).expect("valid JSON line");
        assert_eq!(
            line, expected,
            "byte-stable schema against the sample generator"
        );
        assert!(
            parsed["t_us"].is_i64(),
            "time fields stay raw i64 microseconds"
        );
    }
}

#[test]
fn telemetry_writer_flushes_on_the_250ms_tick_and_survives_drops() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("input.jsonl");
    let mut writer = lumen_capture::TelemetryWriter::create(&path).expect("create");
    writer
        .push(TelemetryEvent::Move {
            t_us: 0,
            u: 0.1,
            v: 0.2,
        })
        .expect("push");
    writer
        .push(TelemetryEvent::Down {
            t_us: 1,
            button: "left".into(),
            u: 0.1,
            v: 0.2,
        })
        .expect("push");
    writer.flush().expect("flush");

    let content = std::fs::read_to_string(&path).unwrap();
    let lines: Vec<&str> = content.lines().collect();
    assert_eq!(lines.len(), 2, "flush persisted both events");
    assert!(lines[0].starts_with(r#"{"kind":"move""#));
    // A writer dropped without an explicit flush must not lose flushed data.
    drop(writer);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), content);
}
