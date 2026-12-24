//! Crash-safe live recording session (M3-1 slices ④–⑤ / M3-2 slice ④).
//! Coordinates [`QpcClock`], platform screen capture (WGC / ScreenCaptureKit),
//! [`SegmentedScreenWriter`], input telemetry + semantic probe worker,
//! optional mic/system audio, optional camera, and 250 ms durable flushing.
//! Parameters live in [`crate::session_config::SessionConfig`].

use std::fs::File;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use lumen_media::{
    AudioCaptureError, AudioCaptureReport, AudioTrackKind, CameraSource, WasapiAudioCapture,
    open_default_remuxer,
};

use crate::CaptureError;
use crate::camera_worker::{CameraWorkerOutcome, run_camera_worker};
use crate::clock::QpcClock;
use crate::finalize::{
    FinalizeInput, FinalizedPackage, RecordedAudioTrack, SEGMENTS_SUBDIR, SessionMeta,
    finalize_recording,
};
#[cfg(target_os = "macos")]
use crate::mac_mouse::{MouseTracker, MouseTrackerHandle};
#[cfg(windows)]
use crate::mouse::{MouseTracker, MouseTrackerHandle, primary_monitor_map};
use crate::platform::{CapturedFrame, PlatformScreenCapture, open_native_camera};
use crate::session_config::SessionConfig;
use crate::session_worker::{
    ProbeReq, SessionOutcome, persist_session_meta, run_probe_worker, run_recorder_loop,
};
use crate::sync::{TrackSyncMetrics, evaluate_sync};
use crate::telemetry::TelemetryEvent;

pub struct RecordingSession {
    config: SessionConfig,
    stop: Arc<AtomicBool>,
    abort: Arc<AtomicBool>,
    mouse: Option<MouseTrackerHandle>,
    mic: Option<WasapiAudioCapture>,
    #[cfg(windows)]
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
                encoder_backend: "native-pending".into(),
                mic_origin_us: None,
                system_origin_us: None,
            },
        )?;

        let (frame_tx, frame_rx) = mpsc::sync_channel::<CapturedFrame>(240);
        let capture = PlatformScreenCapture::start(
            config.fps.max(1),
            &config.excluded_capture_pids,
            cfg!(target_os = "macos") && config.enable_system_audio,
            config.project_dir.join("media/system.wav"),
            config.telemetry_flush_interval,
            &config.target,
            clock,
            origin,
            frame_tx,
        )?;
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
        #[cfg(windows)]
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
        #[cfg(windows)]
        let system_origin_us = system_audio
            .as_ref()
            .map(|_| clock.since_us(&origin).max(0));
        #[cfg(not(windows))]
        let system_origin_us = config
            .enable_system_audio
            .then(|| clock.since_us(&origin).max(0));

        let (mouse, mouse_rx, probe_tx, probe_join) = if config.enable_input_telemetry {
            #[cfg(target_os = "macos")]
            let map = crate::mac_sck_sources::screen_map_for_target(&config.target)?;
            #[cfg(windows)]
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
            if let Some(src) = open_native_camera(camera_override)? {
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
                    frame_rx,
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
            #[cfg(windows)]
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
        #[cfg(windows)]
        let win_sys_report = self.system_audio.take().and_then(|c| {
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
                    "screen frame capture failed: {err}"
                )));
            }
            return Err(CaptureError::NoFrames(
                "no committed segments recorded".into(),
            ));
        }
        #[cfg(windows)]
        let sys_report = win_sys_report;
        #[cfg(not(windows))]
        let sys_report = outcome.system_audio_report;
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
        let mut pkg = std::thread::Builder::new()
            .name("lumen-finalize".into())
            .spawn(move || {
                let remuxer = open_default_remuxer()?;
                finalize_recording(&input, remuxer.as_ref())
            })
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
        #[cfg(windows)]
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
