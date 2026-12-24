//! Background worker loops for [`crate::session::RecordingSession`] (private
//! helper module: recorder cadence loop, dedicated semantic probe worker,
//! and atomic session metadata persistence).

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender};
use std::time::{Duration, Instant};

use lumen_ir::{DirProjectStore, ProjectStore};
#[cfg(not(windows))]
use lumen_media::AudioCaptureReport;
use lumen_media::EncoderConfig;

use crate::CaptureError;
use crate::clock::{QpcClock, QpcOrigin};
use crate::finalize::{SESSION_META_REL, SessionMeta};
use crate::platform::{CapturedFrame, PlatformScreenCapture, foreground_window_signature};
use crate::segmented::{SegmentWriterConfig, SegmentedScreenWriter, native_encoder_factory};
use crate::semantic::{SemanticOutcome, SemanticProbe, missing_semantic_line};
use crate::session_config::SessionConfig;
use crate::telemetry::{ScreenMap, TelemetryEvent, TelemetryWriter};

pub(crate) struct ProbeReq {
    pub(crate) click_id: String,
    pub(crate) t_us: i64,
    pub(crate) u: f32,
    pub(crate) v: f32,
}

pub(crate) struct SessionOutcome {
    pub(crate) committed: Vec<PathBuf>,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) screen_origin_us: i64,
    pub(crate) encoder_backend: String,
    pub(crate) frames_dropped: u64,
    pub(crate) frames_captured: u64,
    pub(crate) capture_err: Option<String>,
    #[cfg(not(windows))]
    pub(crate) system_audio_report: Option<AudioCaptureReport>,
}

pub(crate) fn persist_session_meta(
    project_dir: &Path,
    meta: &SessionMeta,
) -> Result<(), CaptureError> {
    let mut store = DirProjectStore::open(project_dir);
    let bytes = serde_json::to_vec_pretty(meta)
        .map_err(|e| CaptureError::Os(format!("serialize session meta: {e}")))?;
    store.write_atomic(SESSION_META_REL, &bytes)?;
    Ok(())
}

pub(crate) fn run_probe_worker(
    map: ScreenMap,
    disabled_pids: Vec<u32>,
    semantic_path: PathBuf,
    flush_every: Duration,
    rx: Receiver<ProbeReq>,
) {
    let mut probe = match SemanticProbe::new(map) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("[lumen-capture] semantic probe unavailable: {e}");
            return;
        }
    };
    for pid in disabled_pids {
        probe.disable_process(pid);
    }
    let file = match File::create(&semantic_path) {
        Ok(f) => f,
        Err(e) => {
            eprintln!(
                "[lumen-capture] failed to create {}: {e}",
                semantic_path.display()
            );
            return;
        }
    };
    let mut writer = BufWriter::new(file);
    let mut last_flush = Instant::now();
    while let Ok(req) = rx.recv() {
        let px = map.x + (req.u * map.width as f32).round() as i32;
        let py = map.y + (req.v * map.height as f32).round() as i32;
        let line = match probe.probe_click(px, py) {
            SemanticOutcome::Hit(hit) => {
                Some(hit.semantic_line(req.t_us, &req.click_id, req.u, req.v))
            }
            SemanticOutcome::NoElement => {
                Some(missing_semantic_line(req.t_us, &req.click_id, req.u, req.v))
            }
            SemanticOutcome::Throttled => None,
        };
        if let Some(line) = line
            && let Err(e) = writeln!(writer, "{line}")
        {
            eprintln!("[lumen-capture] semantic write error: {e}");
        }
        if last_flush.elapsed() >= flush_every {
            if let Err(e) = writer.flush().and_then(|()| writer.get_ref().sync_all()) {
                eprintln!("[lumen-capture] semantic flush error: {e}");
            }
            last_flush = Instant::now();
        }
    }
    if let Err(e) = writer.flush().and_then(|()| writer.get_ref().sync_all()) {
        eprintln!("[lumen-capture] semantic final flush error: {e}");
    }
}

const SCENE_GRID_W: usize = 32;
const SCENE_GRID_H: usize = 18;
const SCENE_CHECK_US: i64 = 300_000;
const SCENE_DIFF_THRESH: u8 = 16;
const SCENE_CUT_RATIO: f32 = 0.55;

fn sample_luma_grid(nv12: &[u8], width: usize, height: usize) -> [u8; SCENE_GRID_W * SCENE_GRID_H] {
    let mut grid = [0_u8; SCENE_GRID_W * SCENE_GRID_H];
    if width == 0 || height == 0 || nv12.len() < width * height {
        return grid;
    }
    for gy in 0..SCENE_GRID_H {
        let sy = (gy * height) / SCENE_GRID_H;
        for gx in 0..SCENE_GRID_W {
            let sx = (gx * width) / SCENE_GRID_W;
            grid[gy * SCENE_GRID_W + gx] = nv12[sy * width + sx];
        }
    }
    grid
}

fn luma_grid_diff_ratio(
    prev: &[u8; SCENE_GRID_W * SCENE_GRID_H],
    curr: &[u8; SCENE_GRID_W * SCENE_GRID_H],
) -> f32 {
    let changed = prev
        .iter()
        .zip(curr.iter())
        .filter(|(a, b)| a.abs_diff(**b) > SCENE_DIFF_THRESH)
        .count();
    changed as f32 / (SCENE_GRID_W * SCENE_GRID_H) as f32
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run_recorder_loop(
    config: SessionConfig,
    clock: QpcClock,
    origin: QpcOrigin,
    mut capture: PlatformScreenCapture,
    frame_rx: Receiver<CapturedFrame>,
    mouse_rx: Option<Receiver<TelemetryEvent>>,
    probe_tx: Option<SyncSender<ProbeReq>>,
    input_path: PathBuf,
    segments_dir: PathBuf,
    mic_origin_us: Option<i64>,
    system_origin_us: Option<i64>,
    stop: &AtomicBool,
    abort: &AtomicBool,
) -> Result<SessionOutcome, CaptureError> {
    let mut telemetry = TelemetryWriter::create(&input_path)?;
    let mut last_flush = Instant::now();
    let mut click_seq = 0_usize;
    let fps = config.fps.max(1);
    let frame_pts = |idx: usize| -> i64 { (idx as i64 * 1_000_000) / i64::from(fps) };

    let mut writer: Option<SegmentedScreenWriter> = None;
    let mut latest_nv12: Option<Vec<u8>> = None;
    let (mut width, mut height) = (0_u32, 0_u32);
    let mut screen_origin_us = 0_i64;
    let mut video_anchor_us: Option<i64> = None;
    let mut frames_encoded = 0_usize;
    let mut frames_captured = 0_u64;
    let mut last_fg_id = foreground_window_signature().map(|(id, _)| id).unwrap_or(0);
    let mut last_fg_check = Instant::now();
    let mut window_seq = 0_u32;
    let mut prev_luma_grid: Option<(i64, [u8; SCENE_GRID_W * SCENE_GRID_H])> = None;

    let loop_res = (|| -> Result<(), CaptureError> {
        while !stop.load(Ordering::Acquire) {
            drain_mouse(
                mouse_rx.as_ref(),
                probe_tx.as_ref(),
                &mut telemetry,
                &mut click_seq,
            )?;
            if last_fg_check.elapsed() >= Duration::from_millis(100) {
                if let Some((fg_id, fg_name)) = foreground_window_signature()
                    && fg_id != 0
                    && fg_id != last_fg_id
                {
                    last_fg_id = fg_id;
                    window_seq = window_seq.wrapping_add(1);
                    telemetry.push(TelemetryEvent::Window {
                        t_us: clock.since_us(&origin),
                        name: fg_name,
                        page: window_seq,
                    })?;
                }
                last_fg_check = Instant::now();
            }
            if last_flush.elapsed() >= config.telemetry_flush_interval {
                telemetry.flush()?;
                last_flush = Instant::now();
            }
            let mut newest: Option<CapturedFrame> = None;
            while let Ok(frame) = frame_rx.try_recv() {
                frames_captured += 1;
                newest = Some(frame);
            }
            if let Some(frame) = newest {
                if writer.is_none() {
                    if frame.width % 2 != 0 || frame.height % 2 != 0 {
                        return Err(CaptureError::Os(format!(
                            "capture dims {}x{} are odd; NV12 needs even dims",
                            frame.width, frame.height
                        )));
                    }
                    width = frame.width;
                    height = frame.height;
                    let anchor = frame.t_us.max(0);
                    screen_origin_us = anchor;
                    video_anchor_us = Some(anchor);
                    let w = SegmentedScreenWriter::new(
                        SegmentWriterConfig {
                            segments_dir: segments_dir.clone(),
                            encoder: EncoderConfig {
                                width,
                                height,
                                fps,
                                bitrate_bps: config.bitrate_bps,
                            },
                            segment_duration_us: config.segment_duration_us,
                        },
                        native_encoder_factory(),
                    )?;
                    writer = Some(w);
                }
                // The encoder is locked to the first frame's geometry. A later size
                // change (window resize under a window capture, display mode switch)
                // used to be dropped silently, freezing the picture while time went on.
                if frame.width != width || frame.height != height {
                    return Err(CaptureError::Os(format!(
                        "frame size changed from {width}x{height} to {}x{} mid-recording; \
                         stopping so the segments recorded so far are finalized",
                        frame.width, frame.height
                    )));
                }
                {
                    let now_t = frame.t_us.max(0);
                    let nv12 = frame.into_nv12();
                    let should_check = prev_luma_grid
                        .as_ref()
                        .is_none_or(|(prev_t, _)| now_t - *prev_t >= SCENE_CHECK_US);
                    if should_check {
                        let grid = sample_luma_grid(&nv12, width as usize, height as usize);
                        if let Some((_, prev)) = &prev_luma_grid {
                            let ratio = luma_grid_diff_ratio(prev, &grid);
                            if ratio > SCENE_CUT_RATIO {
                                window_seq = window_seq.wrapping_add(1);
                                telemetry.push(TelemetryEvent::Window {
                                    t_us: now_t,
                                    name: format!("scene_cut:{ratio:.2}"),
                                    page: window_seq,
                                })?;
                            }
                        }
                        prev_luma_grid = Some((now_t, grid));
                    }
                    latest_nv12 = Some(nv12);
                }
            }
            let anchor = video_anchor_us.unwrap_or_else(|| clock.since_us(&origin));
            let elapsed_us = (clock.since_us(&origin) - anchor).max(0);
            if let Some(nv12) = latest_nv12.as_deref()
                && let Some(w) = writer.as_mut()
            {
                let first_open = w.backend_label().is_none();
                while frame_pts(frames_encoded) <= elapsed_us {
                    w.write_frame(nv12)?;
                    frames_encoded += 1;
                }
                if first_open && let Some(label) = w.backend_label() {
                    let _ = persist_session_meta(
                        &config.project_dir,
                        &SessionMeta {
                            project_id: config.project_id.clone(),
                            fps,
                            width,
                            height,
                            screen_origin_us,
                            encoder_backend: label.to_owned(),
                            mic_origin_us,
                            system_origin_us,
                        },
                    );
                }
            }
            let wait_us = (frame_pts(frames_encoded) - (clock.since_us(&origin) - anchor))
                .clamp(1_000, 15_000);
            std::thread::sleep(Duration::from_micros(wait_us as u64));
        }
        Ok(())
    })();

    capture.stop();
    #[cfg(not(windows))]
    let system_audio_report = capture.take_system_audio_report();
    let frames_dropped = capture.dropped_frames();
    let capture_err = capture.last_error();
    if abort.load(Ordering::Acquire) {
        let _ = telemetry.flush();
        let committed = writer
            .map(SegmentedScreenWriter::abort_unfinalized)
            .unwrap_or_default();
        return Ok(SessionOutcome {
            committed,
            width,
            height,
            screen_origin_us,
            encoder_backend: "aborted".into(),
            frames_dropped,
            frames_captured,
            capture_err,
            #[cfg(not(windows))]
            system_audio_report: None,
        });
    }
    let _ = drain_mouse(
        mouse_rx.as_ref(),
        probe_tx.as_ref(),
        &mut telemetry,
        &mut click_seq,
    );
    telemetry.flush()?;
    drop(probe_tx);
    loop_res?;
    let (committed, encoder_backend) = match writer {
        Some(w) => {
            let s = w.finish()?;
            (
                s.committed,
                s.backend_label.unwrap_or_else(|| "native".into()),
            )
        }
        None => (Vec::new(), "none".into()),
    };
    Ok(SessionOutcome {
        committed,
        width,
        height,
        screen_origin_us,
        encoder_backend,
        frames_dropped,
        frames_captured,
        capture_err,
        #[cfg(not(windows))]
        system_audio_report,
    })
}

pub(crate) fn drain_mouse(
    mouse_rx: Option<&Receiver<TelemetryEvent>>,
    probe_tx: Option<&SyncSender<ProbeReq>>,
    telemetry: &mut TelemetryWriter,
    seq: &mut usize,
) -> Result<(), CaptureError> {
    let Some(rx) = mouse_rx else { return Ok(()) };
    while let Ok(ev) = rx.try_recv() {
        if let TelemetryEvent::Down { t_us, u, v, .. } = &ev {
            let click_id = format!("clk_{}", *seq);
            *seq += 1;
            if let Some(tx) = probe_tx {
                let _ = tx.try_send(ProbeReq {
                    click_id,
                    t_us: *t_us,
                    u: *u,
                    v: *v,
                });
            }
        }
        telemetry.push(ev)?;
    }
    Ok(())
}
