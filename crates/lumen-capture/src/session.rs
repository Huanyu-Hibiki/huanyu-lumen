//! Crash-safe live recording session (M3-1 slices ④–⑤).
//!
//! Coordinates [`QpcClock`], [`WinWgcCapture`], [`SegmentedScreenWriter`],
//! optional [`MouseTracker`] + dedicated STA [`SemanticProbe`] worker,
//! optional WASAPI dual-track audio (`media/mic.wav`, `media/system.wav`),
//! optional camera capture (`media/camera.mp4`), and 250 ms durable telemetry
//! flushing.

use std::fs::File;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use lumen_media::{
    AudioCaptureError, AudioCaptureReport, AudioTrackKind, CameraError, CameraSource,
    MfCameraSource, MfStreamCopyRemuxer, WasapiAudioCapture,
};

use crate::CaptureError;
use crate::camera_worker::{CameraWorkerOutcome, run_camera_worker};
use crate::clock::QpcClock;
use crate::finalize::{
    FinalizeInput, FinalizedPackage, RecordedAudioTrack, SEGMENTS_SUBDIR, SessionMeta,
    finalize_recording,
};
use crate::mouse::{MouseTracker, MouseTrackerHandle, primary_monitor_map};
use crate::segmented::DEFAULT_SEGMENT_DURATION_US;
use crate::session_worker::{
    ProbeReq, SessionOutcome, persist_session_meta, run_probe_worker, run_recorder_loop,
};
use crate::sync::{TrackSyncMetrics, evaluate_sync};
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
    pub enable_mic: bool,
    pub enable_system_audio: bool,
    pub enable_camera: bool,
    pub camera_bitrate_bps: u32,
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
            enable_mic: false,
            enable_system_audio: false,
            enable_camera: false,
            camera_bitrate_bps: 4_000_000,
        }
    }

    pub fn with_av(mut self, mic: bool, system_audio: bool, camera: bool) -> Self {
        self.enable_mic = mic;
        self.enable_system_audio = system_audio;
        self.enable_camera = camera;
        self
    }
}

pub struct RecordingSession {
    config: SessionConfig,
    stop: Arc<AtomicBool>,
    abort: Arc<AtomicBool>,
    mouse: Option<MouseTrackerHandle>,
    mic: Option<WasapiAudioCapture>,
    system_audio: Option<WasapiAudioCapture>,
    recorder_join: Option<JoinHandle<Result<SessionOutcome, CaptureError>>>,
    camera_join: Option<JoinHandle<Result<CameraWorkerOutcome, CaptureError>>>,
    probe_join: Option<JoinHandle<()>>,
}

fn start_audio_optional(
    kind: AudioTrackKind,
    path: PathBuf,
    now_us: Arc<dyn Fn() -> i64 + Send + Sync>,
    flush_every: Duration,
) -> Result<Option<WasapiAudioCapture>, CaptureError> {
    match WasapiAudioCapture::start(kind, path, now_us, flush_every) {
        Ok(cap) => Ok(Some(cap)),
        Err(AudioCaptureError::NoDevice(_)) => Ok(None),
        Err(e) => Err(CaptureError::Audio(e)),
    }
}

fn audio_track_and_metric(
    name: &'static str,
    rel_path: &str,
    report: AudioCaptureReport,
) -> Option<(RecordedAudioTrack, TrackSyncMetrics)> {
    if report.duration_us <= 0 {
        return None;
    }
    let drift = (report.duration_us - report.wall_span_us).abs();
    let track = RecordedAudioTrack {
        rel_path: rel_path.to_owned(),
        sample_rate: report.sample_rate,
        channels: u32::from(report.channels),
        duration_us: report.duration_us,
        origin_us: report.origin_us,
    };
    let metric = TrackSyncMetrics {
        name,
        origin_us: report.origin_us,
        duration_us: report.duration_us,
        clock_drift_us: drift,
    };
    Some((track, metric))
}

impl RecordingSession {
    pub fn start(config: SessionConfig) -> Result<Self, CaptureError> {
        Self::start_with_camera(config, None)
    }

    pub fn start_with_camera(
        config: SessionConfig,
        camera_override: Option<Box<dyn CameraSource>>,
    ) -> Result<Self, CaptureError> {
        let segments_dir = config.project_dir.join(SEGMENTS_SUBDIR);
        let input_path = config.project_dir.join("telemetry/input.jsonl");
        let semantic_path = config.project_dir.join("telemetry/semantic.jsonl");
        std::fs::create_dir_all(&segments_dir)?;
        std::fs::create_dir_all(config.project_dir.join("media"))?;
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
                mic_origin_us: None,
                system_origin_us: None,
            },
        )?;

        let (wgc_tx, wgc_rx) = mpsc::sync_channel::<WgcFrame>(240);
        let capture = WinWgcCapture::start(clock, origin, wgc_tx)?;
        let now_us: Arc<dyn Fn() -> i64 + Send + Sync> = Arc::new(move || clock.since_us(&origin));

        let mic = if config.enable_mic {
            start_audio_optional(
                AudioTrackKind::Mic,
                config.project_dir.join("media/mic.wav"),
                Arc::clone(&now_us),
                config.telemetry_flush_interval,
            )?
        } else {
            None
        };
        let mic_origin_us = mic.as_ref().map(|_| clock.since_us(&origin).max(0));
        let system_audio = if config.enable_system_audio {
            start_audio_optional(
                AudioTrackKind::SystemLoopback,
                config.project_dir.join("media/system.wav"),
                Arc::clone(&now_us),
                config.telemetry_flush_interval,
            )?
        } else {
            None
        };
        let system_origin_us = system_audio
            .as_ref()
            .map(|_| clock.since_us(&origin).max(0));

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
        let camera_join = if config.enable_camera {
            let source: Option<Box<dyn CameraSource>> = match camera_override {
                Some(s) => Some(s),
                None => match MfCameraSource::open(0) {
                    Ok(c) => Some(Box::new(c)),
                    Err(CameraError::NoDevice) => None,
                    Err(e) => return Err(CaptureError::Camera(e)),
                },
            };
            if let Some(src) = source {
                let cam_out = config.project_dir.join("media/camera.mp4");
                let cam_stop = Arc::clone(&stop);
                let cam_abort = Arc::clone(&abort);
                let cam_br = config.camera_bitrate_bps;
                Some(
                    std::thread::Builder::new()
                        .name("lumen-camera".into())
                        .spawn(move || {
                            run_camera_worker(
                                src, cam_out, cam_br, clock, origin, cam_stop, cam_abort,
                            )
                        })
                        .map_err(|e| CaptureError::Os(format!("spawn camera worker: {e}")))?,
                )
            } else {
                None
            }
        } else {
            None
        };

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
                    mic_origin_us,
                    system_origin_us,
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
            mic,
            system_audio,
            recorder_join: Some(recorder_join),
            camera_join,
            probe_join,
        })
    }

    pub fn stop_and_finalize(mut self) -> Result<FinalizedPackage, CaptureError> {
        if let Some(m) = self.mouse.take() {
            m.stop();
        }
        self.stop.store(true, Ordering::Release);
        let mic_report = self.mic.take().and_then(|c| {
            c.stop()
                .map_err(|e| eprintln!("[lumen-capture] mic stop failed: {e}"))
                .ok()
        });
        let sys_report = self.system_audio.take().and_then(|c| {
            c.stop()
                .map_err(|e| eprintln!("[lumen-capture] system audio stop failed: {e}"))
                .ok()
        });
        let outcome = self
            .recorder_join
            .take()
            .expect("recorder running")
            .join()
            .map_err(|_| CaptureError::Os("recorder thread panicked".into()))??;
        let cam_outcome = match self.camera_join.take() {
            Some(j) => Some(
                j.join()
                    .map_err(|_| CaptureError::Os("camera thread panicked".into()))??,
            ),
            None => None,
        };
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
        let mut metrics = Vec::new();
        let mic = mic_report
            .and_then(|r| audio_track_and_metric("mic", "media/mic.wav", r))
            .map(|(t, m)| {
                metrics.push(m);
                t
            });
        let system_audio = sys_report
            .and_then(|r| audio_track_and_metric("system", "media/system.wav", r))
            .map(|(t, m)| {
                metrics.push(m);
                t
            });
        let camera = cam_outcome.and_then(|c| c.track);
        let input = FinalizeInput {
            project_root: self.config.project_dir.clone(),
            project_id: self.config.project_id.clone(),
            width: outcome.width,
            height: outcome.height,
            fps: self.config.fps.max(1),
            screen_origin_us: outcome.screen_origin_us,
            encoder_backend: outcome.encoder_backend,
            segments: outcome.committed,
            camera,
            mic,
            system_audio,
        };
        // Finalize runs on a fresh MTA thread so callers on STA threads (e.g.
        // Tauri main thread) never trip `RPC_E_CHANGED_MODE` in Media Foundation.
        let mut pkg = std::thread::Builder::new()
            .name("lumen-finalize".into())
            .spawn(move || finalize_recording(&input, &MfStreamCopyRemuxer))
            .map_err(|e| CaptureError::Os(format!("spawn finalize: {e}")))?
            .join()
            .map_err(|_| CaptureError::Os("finalize thread panicked".into()))??;
        pkg.sync_report = evaluate_sync(&metrics, &[]);
        Ok(pkg)
    }

    pub fn abort_without_finalize(mut self) {
        self.shutdown_abort();
    }

    fn shutdown_abort(&mut self) {
        self.abort.store(true, Ordering::Release);
        self.stop.store(true, Ordering::Release);
        if let Some(m) = self.mouse.take() {
            m.stop();
        }
        if let Some(a) = self.mic.take() {
            a.abort();
        }
        if let Some(a) = self.system_audio.take() {
            a.abort();
        }
        if let Some(join) = self.recorder_join.take() {
            let _ = join.join();
        }
        if let Some(join) = self.camera_join.take() {
            let _ = join.join();
        }
        if let Some(join) = self.probe_join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for RecordingSession {
    fn drop(&mut self) {
        self.shutdown_abort();
    }
}
