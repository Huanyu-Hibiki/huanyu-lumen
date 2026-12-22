//! Unattended real-machine diagnostics for the slice-⑤ exit gates
//! (fps ≥ 55, slot alignment ≤ 1 px). Enabled with `LUMEN_DIAG=1`: the shell
//! sweeps window sizes, records present-to-present intervals and the
//! frontend-measured slot placement deltas, writes
//! `.scratch/diag/report.json`, then exits 0 — the compound
//! `windows-tauri-background-e2e-verification-pattern` (background launch,
//! disk-byte assertions, no human timing).
//!
//! Pixel correctness is pinned by golden images; this module verifies the
//! *live* window path: swapchain throughput on the real WebView2 parent and
//! the CSS→physical placement chain end to end.

/// Per-axis delta between expected and actual child rect, physical px.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AlignDelta {
    pub dx: i32,
    pub dy: i32,
    pub dw: i32,
    pub dh: i32,
}

pub fn align_delta(expected: [i32; 4], actual: [i32; 4]) -> AlignDelta {
    AlignDelta {
        dx: actual[0] - expected[0],
        dy: actual[1] - expected[1],
        dw: actual[2] - expected[2],
        dh: actual[3] - expected[3],
    }
}

/// Slice-⑤ gate: every axis within one physical pixel.
pub fn within_1px(d: &AlignDelta) -> bool {
    d.dx.abs() <= 1 && d.dy.abs() <= 1 && d.dw.abs() <= 1 && d.dh.abs() <= 1
}

/// Percentile of an already-sorted slice (spike `percentile` semantics:
/// nearest-rank via `(len-1) * p` rounded).
pub fn percentile_sorted(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let rank = (((sorted.len() - 1) as f64) * p).round() as usize;
    sorted[rank.min(sorted.len() - 1)]
}

/// Throughput block (spike `throughput_stats` shape).
pub fn fps_block(
    intervals_ms: &[f64],
    elapsed_secs: f64,
    surface: (u32, u32),
) -> serde_json::Value {
    let mut sorted = intervals_ms.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = sorted.len();
    let mean = if n > 0 {
        sorted.iter().sum::<f64>() / n as f64
    } else {
        0.0
    };
    serde_json::json!({
        "frames": n,
        "fps": if elapsed_secs > 0.0 { n as f64 / elapsed_secs } else { 0.0 },
        "mean_ms": mean,
        "p50_ms": percentile_sorted(&sorted, 0.50),
        "p95_ms": percentile_sorted(&sorted, 0.95),
        "p99_ms": percentile_sorted(&sorted, 0.99),
        "max_ms": sorted.last().copied().unwrap_or(0.0),
        "over_20ms": sorted.iter().filter(|ms| **ms > 20.0).count(),
        "over_33ms": sorted.iter().filter(|ms| **ms > 33.0).count(),
        "surface_px": [surface.0, surface.1],
    })
}

/// Sweep blocks: four fixed sizes plus the screen-max block that carries the
/// primary fps gate (its slot approaches 1080p).
const SWEEP: [(&str, (i32, i32)); 4] = [
    ("1280x820", (1280, 820)),
    ("1100x700", (1100, 700)),
    ("960x640", (960, 640)),
    ("1500x950", (1500, 950)),
];
const BLOCK_MS: u64 = 1500;
const BOOT_WAIT_MS: u64 = 2500;
const FPS_GATE: f64 = 55.0;

/// Runs the unattended protocol and exits the app when done.
#[cfg(windows)]
pub fn run_protocol(handle: tauri::AppHandle, parent_hwnd: isize, child_hwnd: isize) {
    use std::sync::atomic::Ordering;
    use tauri::Manager;
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClientRect, GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN,
    };

    let Some(state) = super::DIAG.get() else {
        handle.exit(1);
        return;
    };
    std::thread::sleep(std::time::Duration::from_millis(BOOT_WAIT_MS));

    let screen_w = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let screen_h = unsafe { GetSystemMetrics(SM_CYSCREEN) };
    let mut sweep: Vec<(String, (i32, i32))> = SWEEP
        .iter()
        .map(|(label, size)| ((*label).to_owned(), *size))
        .collect();
    sweep.push((
        "screen-max".to_owned(),
        ((screen_w - 40).max(640), (screen_h - 80).max(480)),
    ));
    // Block 0 must differ from the configured window size (1280×820) so the
    // first resize actually fires the ResizeObserver → placement samples.
    sweep[0] = ("1200x780".to_owned(), (1200, 780));

    let mut blocks = Vec::new();
    for (idx, (label, (w, h))) in sweep.iter().enumerate() {
        state.size_idx.store(idx, Ordering::Relaxed);
        if let Some(window) = handle.get_webview_window("main") {
            let _ = window.set_size(tauri::PhysicalSize::new(*w as u32, *h as u32));
        }
        std::thread::sleep(std::time::Duration::from_millis(BLOCK_MS));
        let block_intervals: Vec<f64> = state
            .intervals
            .lock()
            .expect("intervals lock")
            .iter()
            .filter(|(i, _)| *i == idx)
            .map(|(_, ms)| *ms)
            .collect();
        let mut rc = RECT::default();
        let _ = unsafe { GetClientRect(HWND(child_hwnd as *mut _), &mut rc) };
        let surface = (
            (rc.right - rc.left).max(0) as u32,
            (rc.bottom - rc.top).max(0) as u32,
        );
        let fps = fps_block(&block_intervals, BLOCK_MS as f64 / 1000.0, surface);
        let placements = state.placements.lock().expect("placements lock");
        let for_idx: Vec<&serde_json::Value> = placements
            .iter()
            .filter(|p| p["size_idx"].as_u64() == Some(idx as u64))
            .collect();
        let align_all_pass = for_idx
            .iter()
            .all(|p| p["pass_within_1px"].as_bool() == Some(true));
        blocks.push(serde_json::json!({
            "label": label,
            "window_px": [w, h],
            "fps": fps,
            "fps_gate_pass": fps["fps"].as_f64().map(|f| f >= FPS_GATE),
            "align_last": for_idx.last().cloned(),
            "align_all_pass": align_all_pass,
            "align_samples": for_idx.len(),
        }));
        drop(placements);
    }

    let fps_gate = blocks
        .iter()
        .all(|b| b["fps_gate_pass"].as_bool() == Some(true));
    let align_gate = blocks
        .iter()
        .all(|b| b["align_all_pass"].as_bool() == Some(true));
    let report = serde_json::json!({
        "protocol": "LUMEN_DIAG=1 (background launch, self-exiting)",
        "monitor_px": [screen_w, screen_h],
        "parent_hwnd": parent_hwnd,
        "child_hwnd": child_hwnd,
        "gates": {
            "fps_ge_55_all_blocks": fps_gate,
            "align_within_1px_all": align_gate,
            "pass": fps_gate && align_gate,
        },
        "blocks": blocks,
        "notes": "first frame per block absorbs the resize burst (excluded); intervals are present-to-present; alignment = frontend CSS rect × dpr vs GetWindowRect − parent client origin",
    });
    let out_dir = std::path::Path::new(".scratch/diag");
    let _ = std::fs::create_dir_all(out_dir);
    let path = out_dir.join("report.json");
    let written = std::fs::write(
        &path,
        serde_json::to_string_pretty(&report).unwrap_or_default(),
    );
    eprintln!(
        "[lumen-diag] gates pass={} fps={} align={} report={:?} ({written:?})",
        report["gates"]["pass"],
        fps_gate,
        align_gate,
        path.display()
    );
    handle.exit(0);
}

#[cfg(test)]
mod golden {
    use super::*;

    /// Hand-computed: nearest-rank over a 4-sample sorted slice.
    #[test]
    fn percentiles_match_nearest_rank_table() {
        let s = [10.0, 20.0, 30.0, 40.0];
        assert_eq!(percentile_sorted(&s, 0.50), 30.0); // rank round(1.5) = 2
        assert_eq!(percentile_sorted(&s, 0.95), 40.0); // rank round(2.85) = 3
        assert_eq!(percentile_sorted(&s, 0.99), 40.0);
        assert_eq!(percentile_sorted(&s, 0.0), 10.0);
        assert_eq!(percentile_sorted(&[], 0.5), 0.0);
    }

    #[test]
    fn align_delta_and_gate() {
        // Expected (13,25,376,211), actual one pixel off in two axes.
        let d = align_delta([13, 25, 376, 211], [13, 26, 375, 211]);
        assert_eq!((d.dx, d.dy, d.dw, d.dh), (0, 1, -1, 0));
        assert!(within_1px(&d));
        let bad = align_delta([13, 25, 376, 211], [13, 27, 376, 211]);
        assert!(!within_1px(&bad));
    }

    #[test]
    fn fps_block_counts_and_gates() {
        let v = vec![16.6_f64; 60];
        let block = fps_block(&v, 1.0, (1856, 1044));
        assert_eq!(block["frames"], 60);
        assert_eq!(block["fps"], 60.0);
        assert_eq!(block["over_33ms"], 0);
        assert_eq!(block["surface_px"][0], 1856);
        let slow = fps_block(&[35.0; 10], 1.0, (100, 100));
        assert_eq!(slow["over_33ms"], 10);
    }
}
