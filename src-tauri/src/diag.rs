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

use std::sync::Mutex;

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
#[cfg(windows)]
const SWEEP: [(&str, (i32, i32)); 4] = [
    ("1280x820", (1280, 820)),
    ("1100x700", (1100, 700)),
    ("960x640", (960, 640)),
    ("1500x950", (1500, 950)),
];
#[cfg(windows)]
const BLOCK_MS: u64 = 1500;
#[cfg(windows)]
const BOOT_WAIT_MS: u64 = 2500;
#[cfg(windows)]
const FPS_GATE: f64 = 55.0;

/// Playback exit-gate diagnostics (M1-2: 30 s continuous playback, A/V
/// clock error < 16 ms, fps >= 55). Enabled with `LUMEN_DIAG_PLAYBACK=1`;
/// the clock runs muted for unattended runs (the WASAPI clock still
/// advances in real time).
pub struct PlaybackDiag {
    pub started: std::time::Instant,
    pub duration: std::time::Duration,
    /// (audio position us, presented frame pts us, present-to-present ms).
    pub samples: Mutex<Vec<(i64, i64, f64)>>,
    pub reported: std::sync::atomic::AtomicBool,
}

static PLAYBACK_DIAG: std::sync::OnceLock<PlaybackDiag> = std::sync::OnceLock::new();

/// Initialises the playback diagnostics from the environment; `None` when
/// `LUMEN_DIAG_PLAYBACK != 1`.
pub fn init_playback_diag() -> Option<&'static PlaybackDiag> {
    if std::env::var("LUMEN_DIAG_PLAYBACK").ok().as_deref() != Some("1") {
        return None;
    }
    let secs: u64 = std::env::var("LUMEN_DIAG_PLAYBACK_SECS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(30);
    PLAYBACK_DIAG
        .set(PlaybackDiag {
            started: std::time::Instant::now(),
            duration: std::time::Duration::from_secs(secs),
            samples: Mutex::new(Vec::new()),
            reported: std::sync::atomic::AtomicBool::new(false),
        })
        .ok();
    PLAYBACK_DIAG.get()
}

pub fn playback_diag() -> Option<&'static PlaybackDiag> {
    PLAYBACK_DIAG.get()
}

/// A/V error statistics: `|frame pts - audio position|` per presented frame.
/// Gate: p95 within the 16 ms A/V tolerance (plan M1-2); the max and the
/// over-tolerance count are reported for review.
pub fn av_error_block(errors_us: &[i64]) -> serde_json::Value {
    let mut sorted = errors_us.iter().map(|e| e.abs()).collect::<Vec<i64>>();
    sorted.sort();
    let n = sorted.len();
    let pct = |p: f64| -> i64 {
        if n == 0 {
            0
        } else {
            sorted[(((n - 1) as f64 * p).round() as usize).min(n - 1)]
        }
    };
    let over_16 = sorted.iter().filter(|e| **e > 16_000).count();
    serde_json::json!({
        "samples": n,
        "abs_p50_us": pct(0.50),
        "abs_p95_us": pct(0.95),
        "abs_max_us": sorted.last().copied().unwrap_or(0),
        "over_16ms_count": over_16,
        "gate_p95_pass_16ms": n > 0 && pct(0.95) < 16_000,
    })
}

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

/// Under diagnostics: compare the just-placed child rect against the
/// expected CSS->physical mapping, relative to the parent client origin.
#[cfg(windows)]
pub(crate) fn record_placement(
    d: &crate::DiagState,
    parent_hwnd: isize,
    child_hwnd: isize,
    slot: &crate::SlotPayload,
) {
    use windows::Win32::Foundation::{HWND, POINT, RECT};
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
    unsafe {
        let expected = [
            (slot.x * slot.dpr).round() as i32,
            (slot.y * slot.dpr).round() as i32,
            (slot.width * slot.dpr).round() as i32,
            (slot.height * slot.dpr).round() as i32,
        ];
        let mut origin = POINT { x: 0, y: 0 };
        let _ = ClientToScreen(HWND(parent_hwnd as *mut _), &mut origin);
        let mut rc = RECT::default();
        let _ = GetWindowRect(HWND(child_hwnd as *mut _), &mut rc);
        let actual = [
            rc.left - origin.x,
            rc.top - origin.y,
            rc.right - rc.left,
            rc.bottom - rc.top,
        ];
        let delta = align_delta(expected, actual);
        let entry = serde_json::json!({
            "size_idx": d.size_idx.load(std::sync::atomic::Ordering::Relaxed),
            "expected_px": expected,
            "actual_px": actual,
            "delta": { "dx": delta.dx, "dy": delta.dy, "dw": delta.dw, "dh": delta.dh },
            "pass_within_1px": within_1px(&delta),
        });
        d.placements.lock().expect("placements lock").push(entry);
    }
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

    /// Hand-computed A/V error table: absolute values, nearest-rank p50/p95,
    /// over-tolerance count against the 16 ms A/V gate.
    #[test]
    fn av_error_block_counts_and_gates() {
        let errors = [2_000_i64, -4_000, 8_000, 15_000, 17_000, 30_000];
        let block = av_error_block(&errors);
        assert_eq!(block["samples"], 6);
        // sorted |.|: 2,4,8,15,17,30 → p50 rank round(2.5)=3 → 15 000;
        // p95 rank round(4.75)=5 → 30 000.
        assert_eq!(block["abs_p50_us"], 15_000);
        assert_eq!(block["abs_p95_us"], 30_000);
        assert_eq!(block["abs_max_us"], 30_000);
        assert_eq!(block["over_16ms_count"], 2);
        assert_eq!(block["gate_p95_pass_16ms"], false);

        let clean = av_error_block(&[3_000_i64; 20]);
        assert_eq!(clean["gate_p95_pass_16ms"], true);

        let empty = av_error_block(&[]);
        assert_eq!(empty["samples"], 0);
        assert_eq!(empty["gate_p95_pass_16ms"], false);
    }
}
