//! Headless export exit-gate (M1-4): `LUMEN_DIAG_EXPORT=1` runs the 30 s
//! 1080p60 same-source export headless, writes
//! `.scratch/diag/export-report.json`, then signals the caller to exit —
//! the compound background-e2e pattern (disk-byte assertions, no human
//! timing).

use std::path::Path;
use std::time::Instant;

use serde::Serialize;

use crate::export_service::{ExportConfig, ExportStageTimings, export_segment};

#[derive(Debug, Serialize)]
pub struct ExportReport {
    pub gate_pass_10s: bool,
    pub wall_secs: f64,
    pub frames: usize,
    pub content_seconds: i64,
    pub export_fps: f64,
    pub ssim_frame0: f64,
    pub ssim_gate_pass: bool,
    pub encoder_backend: String,
    pub timings: ExportStageTimings,
    pub out_path: String,
}

/// Runs the 30 s 1080p60 export, times it, writes the report, and returns
/// the report for the caller's summary. Content: the standard sample
/// package screen track (identity zoom; the sample gradient canvas + video
/// card), encoded at 24 Mbps.
pub fn run_export_gate(samples_root: &Path) -> ExportReport {
    let started = Instant::now();
    let source = samples_root.join("media/screen-000.mp4");
    // samples_root = <repo>/.scratch/samples/lumen-sample.lumenproj → the
    // diag output lives alongside the samples dir in .scratch.
    let out_dir = samples_root
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.parent())
        .map(|p| p.join(".scratch/diag"))
        .unwrap_or_else(|| std::path::PathBuf::from(".scratch/diag"));
    let _ = std::fs::create_dir_all(&out_dir);
    let out = out_dir.join("lumen-export-30s.mp4");
    let _ = std::fs::remove_file(&out);

    let config = ExportConfig {
        seconds: 30,
        width: 1920,
        height: 1080,
        bitrate_bps: 24_000_000,
    };
    let result = export_segment(&source, &out, config);
    let wall_secs = started.elapsed().as_secs_f64();

    let (frames, duration_us, ssim_frame0, encoder_backend, timings, out_path) = match result {
        Ok(r) => (
            r.frames,
            r.duration_us,
            r.ssim_frame0,
            r.encoder_backend,
            r.timings,
            r.path.display().to_string(),
        ),
        Err(e) => {
            eprintln!("[lumen-diag] export FAILED: {e}");
            (
                0,
                0,
                0.0,
                "failed".into(),
                ExportStageTimings::default(),
                format!("FAILED: {e}"),
            )
        }
    };
    let export_fps = if wall_secs > 0.0 {
        frames as f64 / wall_secs
    } else {
        0.0
    };
    let report = ExportReport {
        gate_pass_10s: wall_secs < 10.0 && frames > 0,
        wall_secs,
        frames,
        content_seconds: duration_us / 1_000_000,
        export_fps,
        ssim_frame0,
        ssim_gate_pass: ssim_frame0 >= 0.995,
        encoder_backend,
        timings,
        out_path,
    };
    let path = out_dir.join("export-report.json");
    let written = std::fs::write(
        &path,
        serde_json::to_string_pretty(&report).unwrap_or_default(),
    );
    eprintln!(
        "[lumen-diag] export gate pass={} wall={wall_secs:.2}s frames={frames} ssim={:.4} backend=\"{}\" decode={:.2}s gpu={:.2}s encode={:.2}s finalize={:.2}s ssim_t={:.2}s report={:?} ({written:?})",
        report.gate_pass_10s,
        report.ssim_frame0,
        report.encoder_backend,
        report.timings.decode_active_secs,
        report.timings.gpu_active_secs,
        report.timings.encode_active_secs,
        report.timings.finalize_secs,
        report.timings.ssim_secs,
        path.display()
    );
    report
}

/// Headless export exit gate (M1-4): `LUMEN_DIAG_EXPORT=1` runs the 30 s
/// 1080p60 same-source export headless (no window), writes
/// `.scratch/diag/export-report.json`, then exits the process — the
/// background-e2e pattern: disk-byte assertions, no human timing.
pub fn run_export_gate_or_continue(samples_root: &std::path::Path) {
    if std::env::var("LUMEN_DIAG_EXPORT").ok().as_deref() != Some("1") {
        return;
    }
    let started = Instant::now();
    let report = run_export_gate(samples_root);
    eprintln!(
        "[lumen-diag] export gate pass={} wall={:.2}s (total {}s)",
        report.gate_pass_10s,
        report.wall_secs,
        started.elapsed().as_secs()
    );
    std::process::exit(if report.gate_pass_10s { 0 } else { 1 });
}
