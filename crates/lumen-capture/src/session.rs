//! Crash-safe live recording session (M3-1 slice ④).
//!
//! Coordinates [`QpcClock`], [`WinWgcCapture`], [`SegmentedScreenWriter`],
//! optional [`MouseTracker`] + dedicated STA [`SemanticProbe`] worker, and
//! 250 ms durable telemetry flushing. Normal stop finalizes via
//! [`finalize_recording`]; abort drops the active segment unfinalized so
//! [`crate::recover_recording`] can rebuild from committed segments.

use std::fs::File;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use lumen_media::MfStreamCopyRemuxer;

use crate::CaptureError;
use crate::clock::QpcClock;
use crate::finalize::{
    FinalizeInput, FinalizedPackage, SEGMENTS_SUBDIR, SessionMeta, finalize_recording,
};
use crate::mouse::{MouseTracker, MouseTrackerHandle, primary_monitor_map};
use crate::segmented::DEFAULT_SEGMENT_DURATION_US;
use crate::session_worker::{
    ProbeReq, SessionOutcome, persist_session_meta, run_probe_worker, run_recorder_loop,
};
use crate::telemetry::TelemetryEvent;
use crate::wgc::{WgcFrame, WinWgcCapture};

#[derive(Debug, Clone)]
pub struct SessionConfig {
    pub project_dir: PathBuf,
    pub project_id: String,
    pub fps: u32,
    pub bitrate_bps: u32,
    pub segment_duration_us: i64,
    pub telemetry_flush_interval: Duration,
    pub enable_input_telemetry: bool,
    pub disabled_pids: Vec<u32>,
}

impl SessionConfig {
    pub fn new(project_dir: impl Into<PathBuf>, project_id: impl Into<String>) -> Self {
        Self {
            project_dir: project_dir.into(),
            project_id: project_id.into(),
            fps: 30,
            bitrate_bps: 8_000_000,
            segment_duration_us: DEFAULT_SEGMENT_DURATION_US,
            telemetry_flush_interval: Duration::from_millis(250),
            enable_input_telemetry: true,
            disabled_pids: Vec::new(),
        }
    }
}

pub struct RecordingSession {
    config: SessionConfig,
    stop: Arc<AtomicBool>,
    abort: Arc<AtomicBool>,
    mouse: Option<MouseTrackerHandle>,
    recorder_join: Option<JoinHandle<Result<SessionOutcome, CaptureError>>>,
    probe_join: Option<JoinHandle<()>>,
}

impl RecordingSession {
    pub fn start(config: SessionConfig) -> Result<Self, CaptureError> {
        let segments_dir = config.project_dir.join(SEGMENTS_SUBDIR);
        let input_path = config.project_dir.join("telemetry/input.jsonl");
        let semantic_path = config.project_dir.join("telemetry/semantic.jsonl");
        std::fs::create_dir_all(&segments_dir)?;
        std::fs::create_dir_all(config.project_dir.join("telemetry"))?;
        File::create(&semantic_path)?;

        let clock = QpcClock::new();
        let origin = clock.recording_origin();
        persist_session_meta(
            &config.project_dir,
            &SessionMeta {
                project_id: config.project_id.clone(),
                fps: config.fps.max(1),
                width: 0,
                height: 0,
                screen_origin_us: 0,
                encoder_backend: "mf-pending".into(),
            },
        )?;

        let (wgc_tx, wgc_rx) = mpsc::sync_channel::<WgcFrame>(240);
        let capture = WinWgcCapture::start(clock, origin, wgc_tx)?;

        let (mouse, mouse_rx, probe_tx, probe_join) = if config.enable_input_telemetry {
            let map = primary_monitor_map()?;
            let (m_tx, m_rx) = mpsc::channel::<TelemetryEvent>();
            let tracker = MouseTracker::start(clock, origin, map, m_tx)?;
            let (p_tx, p_rx) = mpsc::sync_channel::<ProbeReq>(64);
            let flush_every = config.telemetry_flush_interval;
            let disabled = config.disabled_pids.clone();
            let p_path = semantic_path;
            let p_join = std::thread::Builder::new()
                .name("lumen-semantic-probe".into())
                .spawn(move || run_probe_worker(map, disabled, p_path, flush_every, p_rx))
                .map_err(|e| CaptureError::Os(format!("spawn semantic worker: {e}")))?;
            (Some(tracker), Some(m_rx), Some(p_tx), Some(p_join))
        } else {
            (None, None, None, None)
        };

        let stop = Arc::new(AtomicBool::new(false));
        let abort = Arc::new(AtomicBool::new(false));
        let rec_stop = Arc::clone(&stop);
        let rec_abort = Arc::clone(&abort);
        let rec_cfg = config.clone();
        let recorder_join = std::thread::Builder::new()
            .name("lumen-recorder".into())
            .spawn(move || {
                run_recorder_loop(
                    rec_cfg,
                    clock,
                    origin,
                    capture,
                    wgc_rx,
                    mouse_rx,
                    probe_tx,
                    input_path,
                    segments_dir,
                    &rec_stop,
                    &rec_abort,
                )
            })
            .map_err(|e| CaptureError::Os(format!("spawn recorder worker: {e}")))?;

        Ok(Self {
            config,
            stop,
            abort,
            mouse,
            recorder_join: Some(recorder_join),
            probe_join,
        })
    }

    /// Gracefully stops recording, commits final segment, remuxes and verifies `.lumenproj`.
    pub fn stop_and_finalize(mut self) -> Result<FinalizedPackage, CaptureError> {
        if let Some(m) = self.mouse.take() {
            m.stop();
        }
        self.stop.store(true, Ordering::Release);
        let outcome = self
            .recorder_join
            .take()
            .expect("recorder running")
            .join()
            .map_err(|_| CaptureError::Os("recorder thread panicked".into()))??;
        if let Some(join) = self.probe_join.take() {
            let _ = join.join();
        }
        if outcome.frames_dropped > 0
            && outcome.frames_captured > 0
            && outcome.frames_dropped * 20 > (outcome.frames_captured + outcome.frames_dropped)
        {
            eprintln!(
                "[lumen-capture] queue drop rate >5%: {} dropped, {} captured",
                outcome.frames_dropped, outcome.frames_captured
            );
        }
        if outcome.committed.is_empty() {
            if let Some(err) = outcome.capture_err {
                return Err(CaptureError::Os(format!(
                    "WGC frame readback failed: {err}"
                )));
            }
            return Err(CaptureError::NoFrames(
                "no committed segments recorded".into(),
            ));
        }
        finalize_recording(
            &FinalizeInput {
                project_root: self.config.project_dir.clone(),
                project_id: self.config.project_id.clone(),
                width: outcome.width,
                height: outcome.height,
                fps: self.config.fps.max(1),
                screen_origin_us: outcome.screen_origin_us,
                encoder_backend: outcome.encoder_backend,
                segments: outcome.committed,
            },
            &MfStreamCopyRemuxer,
        )
    }

    /// Aborts immediately without finalizing the active segment or remuxing.
    pub fn abort_without_finalize(mut self) {
        self.abort.store(true, Ordering::Release);
        self.stop.store(true, Ordering::Release);
        if let Some(m) = self.mouse.take() {
            m.stop();
        }
        if let Some(join) = self.recorder_join.take() {
            let _ = join.join();
        }
        if let Some(join) = self.probe_join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for RecordingSession {
    fn drop(&mut self) {
        self.abort.store(true, Ordering::Release);
        self.stop.store(true, Ordering::Release);
        if let Some(m) = self.mouse.take() {
            m.stop();
        }
        if let Some(join) = self.recorder_join.take() {
            let _ = join.join();
        }
        if let Some(join) = self.probe_join.take() {
            let _ = join.join();
        }
    }
}
