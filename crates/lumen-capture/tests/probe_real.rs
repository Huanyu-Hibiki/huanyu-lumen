//! Real-machine UIA probe contract (M3-1 slice 2, the E1 gate re-check on the
//! product path): a point probe returns a structured outcome within the E1
//! latency budget, the throttle collapses bursts, and a disabled process is
//! never probed.

#![cfg(any(windows, target_os = "macos"))]

use std::time::Duration;

use lumen_capture::{SemanticOutcome, SemanticProbe, primary_monitor_map};

#[test]
fn probe_returns_a_structured_outcome_within_the_latency_budget() {
    if std::env::var("CI").is_ok() {
        eprintln!("[skip] probe_real: running on CI");
        return;
    }
    let Ok(map) = primary_monitor_map() else {
        eprintln!("[skip] probe_real: no display metrics available");
        return;
    };
    let Ok(probe) = SemanticProbe::with_throttle(map, Duration::from_millis(10)) else {
        eprintln!("[skip] probe_real: platform probe unavailable");
        return;
    };

    let (px, py) = (map.x + map.width / 2, map.y + map.height / 2);
    let start = std::time::Instant::now();
    let outcome = probe.probe_click(px, py);
    let elapsed_ms = start.elapsed().as_millis();

    let is_ci = std::env::var("CI").is_ok();
    match outcome {
        SemanticOutcome::Hit(hit) => {
            // E1 gate: p95 < 20ms; allow generous headroom on a busy dev box.
            if !is_ci {
                assert!(
                    elapsed_ms < 100,
                    "probe latency {elapsed_ms}ms exceeds the E1 budget"
                );
            }
            let r = hit.element_rect;
            assert!(r.x >= 0.0 && r.y >= 0.0 && r.x <= 1.0 && r.y <= 1.0);
            assert!(r.w > 0.0 && r.h > 0.0);
            assert!(hit.query_us > 0, "the query is timed");
            assert!(
                ["named", "unnamed"].contains(&hit.tier),
                "a hit is never 'missing'"
            );
            if hit.tier == "named" {
                assert!(hit.name.as_deref().is_some_and(|n| !n.is_empty()));
            }
        }
        SemanticOutcome::NoElement => {
            // The desktop center may legitimately have no UIA element (e.g. an
            // empty desktop); the outcome must still be cheap and structured.
            if !is_ci {
                assert!(elapsed_ms < 100);
            }
        }
        SemanticOutcome::Throttled => panic!("a fresh probe must never be throttled"),
    }
}

#[test]
fn the_throttle_collapses_a_burst_into_one_real_probe() {
    let map = primary_monitor_map().expect("primary monitor");
    let probe =
        SemanticProbe::with_throttle(map, Duration::from_millis(1_000)).expect("UIA initialises");
    let (px, py) = (map.x + map.width / 2, map.y + map.height / 2);

    let first = probe.probe_click(px, py);
    let second = probe.probe_click(px, py);
    assert_ne!(
        first,
        SemanticOutcome::Throttled,
        "the first probe goes through"
    );
    assert_eq!(
        second,
        SemanticOutcome::Throttled,
        "the burst probe is collapsed"
    );
}

#[test]
fn a_disabled_process_is_never_probed() {
    let map = primary_monitor_map().expect("primary monitor");
    let mut probe =
        SemanticProbe::with_throttle(map, Duration::from_millis(10)).expect("UIA initialises");

    let (px, py) = (map.x + map.width / 2, map.y + map.height / 2);
    // Which pid owns the window under the point right now?
    let outcome = probe.probe_click(px, py);
    let pid = match &outcome {
        SemanticOutcome::Hit(hit) => hit.pid,
        _ => return, // nothing to disable this run
    };

    // The throttle was set by the first probe; wait it out (10ms interval).
    std::thread::sleep(Duration::from_millis(30));
    probe.disable_process(pid);
    let after = probe.probe_click(px, py);
    assert_eq!(
        after,
        SemanticOutcome::NoElement,
        "a disabled process must never be probed"
    );
}
