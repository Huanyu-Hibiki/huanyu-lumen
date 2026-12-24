//! Unified 3-thread GPU NV12 + MF hardware export pipeline (M1-4), shared by
//! [`export_segment`] and [`crate::export_project::export_project`].

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::time::{Duration, Instant};

use lumen_ir::Canvas;
use lumen_media::{AudioEncoderConfig, DecodedFrame, EncoderConfig, open_video_encoder_for};
use lumen_render::{
    FrameComposer, FrameInput, Nv12Frame, OffscreenNv12Pipeline, WebcamOverlay, ZoomState,
};

use crate::export_audio::{AUDIO_LEAD_US, AudioMuxCursor};
pub use crate::export_audio::{
    ExportConfig, ExportError, ExportResult, ExportStageTimings, MixedAudioTrack,
};

const PIPELINE_DEPTH: usize = 4;
const STALL_TIMEOUT_SECS: u64 = 120;

/// One scheduled output frame fed through the 3-thread GPU NV12 export pipeline.
pub(crate) struct ExportFrameSpec {
    pub(crate) index: usize,
    pub(crate) pts_us: i64,
    pub(crate) source_us: i64,
    pub(crate) zoom: ZoomState,
    pub(crate) cursor: Option<lumen_render::CursorOverlay>,
    pub(crate) webcam: Option<WebcamOverlay>,
    pub(crate) camera_source_us: Option<i64>,
    pub(crate) camera_cutout: bool,
    pub(crate) annotations: Vec<lumen_render::AnnotationOverlay>,
    pub(crate) subtitle: Option<lumen_render::SubtitleOverlay>,
}

struct ScheduledFrame {
    spec: ExportFrameSpec,
    frame: DecodedFrame,
    cam_frame: Option<DecodedFrame>,
    cam_matte: Option<lumen_media::AlphaMatte>,
}

struct Nv12Out {
    index: usize,
    pts_us: i64,
    nv12: Vec<u8>,
}

struct EncodeOutcome {
    written: usize,
    ssim_frame0: f64,
    encoder_backend: String,
    setup_secs: f64,
    encode_active_secs: f64,
    finalize_secs: f64,
    ssim_secs: f64,
}

/// Exports the first `config.seconds` of `source` (identity zoom) via the
/// shared 3-thread GPU NV12 pipeline into an H.264 MP4 at `out`.
pub fn export_segment(
    source: &Path,
    out: &Path,
    config: ExportConfig,
) -> Result<ExportResult, ExportError> {
    let fps = 60_u32;
    let total_frames = (config.seconds * i64::from(fps)).max(0) as usize;
    let schedule = (0..total_frames)
        .map(|index| {
            let pts_us = (index as i64 * 1_000_000) / i64::from(fps);
            ExportFrameSpec {
                index,
                pts_us,
                source_us: pts_us,
                zoom: ZoomState::default(),
                cursor: None,
                webcam: None,
                camera_source_us: None,
                camera_cutout: false,
                annotations: Vec::new(),
                subtitle: None,
            }
        })
        .collect();
    run_export_pipeline(
        source.to_path_buf(),
        None,
        out,
        config.width,
        config.height,
        fps,
        config.bitrate_bps,
        crate::export_camera::default_export_canvas(config.width, config.height),
        schedule,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run_export_pipeline(
    screen_path: PathBuf,
    camera_path: Option<PathBuf>,
    out: &Path,
    width: u32,
    height: u32,
    fps: u32,
    bitrate_bps: u32,
    canvas: Canvas,
    schedule: Vec<ExportFrameSpec>,
    mixed_audio: Option<MixedAudioTrack>,
) -> Result<ExportResult, ExportError> {
    if schedule.is_empty() {
        return Err(ExportError::Failed("no frames to export".into()));
    }
    let scheduled_count = schedule.len();
    let abort = Arc::new(AtomicBool::new(false));
    let (frame_tx, frame_rx) = sync_channel::<ScheduledFrame>(PIPELINE_DEPTH);
    let (nv12_tx, nv12_rx) = sync_channel::<Nv12Out>(PIPELINE_DEPTH);
    let (recycle_tx, recycle_rx) = sync_channel::<Vec<u8>>(PIPELINE_DEPTH + 4);

    let dec_abort = Arc::clone(&abort);
    let decode_thread = std::thread::spawn(move || -> Result<f64, String> {
        let res = (|| -> Result<f64, String> {
            let mut cursor = crate::export_project::DecodeCursor::open(&screen_path, fps)
                .map_err(|e| e.to_string())?;
            let mut cam_state =
                camera_path.and_then(|p| crate::export_camera::CameraExportState::open(&p, fps));
            let mut active = 0.0_f64;
            for spec in schedule {
                let t0 = Instant::now();
                let Some(frame) = cursor.frame_at(spec.source_us).map_err(|e| e.to_string())?
                else {
                    break;
                };
                let (cam_frame, cam_matte) = match (spec.camera_source_us, cam_state.as_mut()) {
                    (Some(cs), Some(st)) => st.sample(cs, spec.camera_cutout),
                    _ => (None, None),
                };
                active += t0.elapsed().as_secs_f64();
                if frame_tx
                    .send(ScheduledFrame {
                        spec,
                        frame,
                        cam_frame,
                        cam_matte,
                    })
                    .is_err()
                {
                    break;
                }
            }
            Ok(active)
        })();
        if res.is_err() {
            dec_abort.store(true, Ordering::Release);
        }
        res
    });

    let gpu_abort = Arc::clone(&abort);
    let gpu_thread = std::thread::spawn(move || -> Result<f64, String> {
        let res = (|| -> Result<f64, String> {
            let mut composer =
                FrameComposer::new_headless().map_err(|e| format!("composer: {e}"))?;
            let mut pipeline = OffscreenNv12Pipeline::<(usize, i64)>::new(&composer, width, height)
                .map_err(|e| format!("nv12 pipeline: {e}"))?;
            let mut active = 0.0_f64;
            let mut disconnected = false;
            for item in frame_rx.iter() {
                let nv12 = Nv12Frame {
                    width: item.frame.width,
                    height: item.frame.height,
                    y: &item.frame.y,
                    y_stride: item.frame.y_stride,
                    uv: &item.frame.uv,
                    uv_stride: item.frame.uv_stride,
                };
                let camera_video = item.cam_frame.as_ref().map(|f| Nv12Frame {
                    width: f.width,
                    height: f.height,
                    y: &f.y,
                    y_stride: f.y_stride,
                    uv: &f.uv,
                    uv_stride: f.uv_stride,
                });
                let camera_matte = item
                    .cam_matte
                    .as_ref()
                    .map(|m| lumen_render::AlphaMatteFrame {
                        width: m.width,
                        height: m.height,
                        alpha: &m.alpha,
                    });
                let input = FrameInput {
                    canvas: &canvas,
                    video: Some(nv12),
                    zoom: item.spec.zoom,
                    cursor: item.spec.cursor,
                    webcam: item.spec.webcam,
                    camera_video,
                    camera_matte,
                    annotations: &item.spec.annotations,
                    subtitle: item.spec.subtitle,
                };
                let t0 = Instant::now();
                let ready = pipeline
                    .submit_into(
                        &mut composer,
                        &input,
                        (item.spec.index, item.spec.pts_us),
                        recycle_rx.try_recv().ok(),
                    )
                    .map_err(|e| format!("gpu frame {}: {e}", item.spec.index))?;
                active += t0.elapsed().as_secs_f64();
                if let Some(((index, pts_us), nv12)) = ready
                    && nv12_tx
                        .send(Nv12Out {
                            index,
                            pts_us,
                            nv12,
                        })
                        .is_err()
                {
                    disconnected = true;
                    break;
                }
            }
            if !disconnected {
                loop {
                    let t0 = Instant::now();
                    let next = pipeline
                        .drain_next_into(&composer, recycle_rx.try_recv().ok())
                        .map_err(|e| format!("gpu drain: {e}"))?;
                    active += t0.elapsed().as_secs_f64();
                    let Some(((index, pts_us), nv12)) = next else {
                        break;
                    };
                    if nv12_tx
                        .send(Nv12Out {
                            index,
                            pts_us,
                            nv12,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }
            Ok(active)
        })();
        if res.is_err() {
            gpu_abort.store(true, Ordering::Release);
        }
        res
    });

    let out_buf = out.to_path_buf();
    let enc_abort = Arc::clone(&abort);
    let encoder_config = EncoderConfig {
        width,
        height,
        fps,
        bitrate_bps,
    };
    let has_audio = mixed_audio.is_some();
    let encode_thread = std::thread::spawn(move || -> Result<EncodeOutcome, String> {
        let t_setup = Instant::now();
        let audio_cfg = mixed_audio.as_ref().map(|a| AudioEncoderConfig {
            sample_rate: a.sample_rate,
            channels: a.channels,
            bitrate_bps: 192_000,
        });
        let mut encoder = open_video_encoder_for(&out_buf, encoder_config, audio_cfg, false)
            .map_err(|e| format!("hardware encoder: {e}"))?;
        let mut audio_cursor = mixed_audio.map(AudioMuxCursor::new);
        let encoder_backend = encoder.backend_label().to_string();
        let setup_secs = t_setup.elapsed().as_secs_f64();

        let mut ref_y: Option<Vec<u8>> = None;
        let mut written = 0_usize;
        let mut active = 0.0_f64;
        let y_bytes = width as usize * height as usize;
        while written < scheduled_count {
            let item = match nv12_rx.recv_timeout(Duration::from_secs(STALL_TIMEOUT_SECS)) {
                Ok(v) => v,
                Err(RecvTimeoutError::Timeout) => {
                    drop(encoder);
                    let _ = std::fs::remove_file(&out_buf);
                    return Err("pipeline stalled > 120 s".into());
                }
                Err(RecvTimeoutError::Disconnected) => break,
            };
            if item.index == 0 {
                ref_y = item.nv12.get(..y_bytes).map(|s| s.to_vec());
            }
            let t0 = Instant::now();
            if let Some(cursor) = audio_cursor.as_mut()
                && let Err(e) = cursor.flush_up_to(encoder.as_mut(), item.pts_us + AUDIO_LEAD_US)
            {
                drop(encoder);
                let _ = std::fs::remove_file(&out_buf);
                return Err(e);
            }
            if let Err(e) = encoder.write_frame(item.pts_us, &item.nv12) {
                drop(encoder);
                let _ = std::fs::remove_file(&out_buf);
                return Err(format!("encode frame {}: {e}", item.index));
            }
            active += t0.elapsed().as_secs_f64();
            written += 1;
            let _ = recycle_tx.try_send(item.nv12);
        }
        drop(nv12_rx);

        if written == 0 || enc_abort.load(Ordering::Acquire) {
            drop(encoder);
            let _ = std::fs::remove_file(&out_buf);
            return Err("export aborted before finalize".into());
        }

        if let Some(cursor) = audio_cursor.as_mut() {
            let t0 = Instant::now();
            if let Err(e) = cursor.flush_remaining(encoder.as_mut()) {
                drop(encoder);
                let _ = std::fs::remove_file(&out_buf);
                return Err(e);
            }
            active += t0.elapsed().as_secs_f64();
        }

        let t_fin = Instant::now();
        if let Err(e) = encoder.finalize() {
            let _ = std::fs::remove_file(&out_buf);
            return Err(format!("encoder finalize: {e}"));
        }
        let finalize_secs = t_fin.elapsed().as_secs_f64();

        let t_ssim = Instant::now();
        let ssim_frame0 = match (
            ref_y,
            crate::export_camera::decoded_frame0_luma(&out_buf, width, height),
        ) {
            (Some(r), Some(e)) => {
                let rf: Vec<f32> = r.iter().map(|&b| b as f32).collect();
                let ef: Vec<f32> = e.iter().map(|&b| b as f32).collect();
                lumen_media::ssim(&rf, &ef, width as usize, height as usize).unwrap_or(0.0)
            }
            _ => 0.0,
        };
        Ok(EncodeOutcome {
            written,
            ssim_frame0,
            encoder_backend,
            setup_secs,
            encode_active_secs: active,
            finalize_secs,
            ssim_secs: t_ssim.elapsed().as_secs_f64(),
        })
    });

    let enc_res = encode_thread
        .join()
        .map_err(|_| ExportError::Failed("encode thread panicked".into()))?;
    let gpu_res = gpu_thread
        .join()
        .map_err(|_| ExportError::Failed("gpu thread panicked".into()))?;
    let dec_res = decode_thread
        .join()
        .map_err(|_| ExportError::Failed("decode thread panicked".into()))?;

    if let Err(e) = dec_res {
        let _ = std::fs::remove_file(out);
        return Err(ExportError::Failed(e));
    }
    if let Err(e) = gpu_res {
        let _ = std::fs::remove_file(out);
        return Err(ExportError::Failed(e));
    }
    let enc = enc_res.map_err(ExportError::Failed)?;
    Ok(ExportResult {
        path: out.to_path_buf(),
        frames: enc.written,
        duration_us: (enc.written as i64 * 1_000_000) / i64::from(fps.max(1)),
        ssim_frame0: enc.ssim_frame0,
        encoder_backend: enc.encoder_backend,
        has_audio,
        timings: ExportStageTimings {
            setup_secs: enc.setup_secs,
            decode_active_secs: dec_res.unwrap_or(0.0),
            gpu_active_secs: gpu_res.unwrap_or(0.0),
            encode_active_secs: enc.encode_active_secs,
            finalize_secs: enc.finalize_secs,
            ssim_secs: enc.ssim_secs,
        },
    })
}
