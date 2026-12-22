//! Same-source hardware export, pipelined (M1-4 slice 3):
//!
//!   decode thread ──NV12──▶ GPU thread (compose + NV12 pack + ring readback) ──NV12──▶ encode thread
//!
//! All three stages initialize and run concurrently across bounded channels.
//! Decoded frames flow through `FrameComposer` + `OffscreenNv12Pipeline`
//! (BT.709 limited-range packing on GPU, ring-buffered async readback), NV12
//! output buffers recycle back from encode to GPU to avoid Windows large-alloc
//! churn, and Media Foundation hardware encoding runs on its own MTA thread.
//! Re-run the 30 s 1080p60 exit gate with `LUMEN_DIAG_EXPORT=1`.

use std::path::Path;
use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::time::{Duration, Instant};

use lumen_ir::{Background, BackgroundKind, Canvas};
use lumen_media::{DecodedFrame, EncoderConfig, VideoEncoder, WinMfEncoder, open_decoder};
use lumen_render::{FrameComposer, FrameInput, Nv12Frame, OffscreenNv12Pipeline, ZoomState};
use serde::Serialize;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ExportError {
    #[error("export failed: {0}")]
    Failed(String),
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ExportStageTimings {
    pub setup_secs: f64,
    pub decode_active_secs: f64,
    pub gpu_active_secs: f64,
    pub encode_active_secs: f64,
    pub finalize_secs: f64,
    pub ssim_secs: f64,
}

#[derive(Debug, Clone)]
pub struct ExportResult {
    pub path: std::path::PathBuf,
    pub frames: usize,
    pub duration_us: i64,
    /// SSIM (luma, 8×8-window mean) of the exported first frame vs the
    /// composed reference. Gate: ≥ 0.995.
    pub ssim_frame0: f64,
    pub encoder_backend: String,
    pub timings: ExportStageTimings,
}

#[derive(Debug, Clone)]
pub struct ExportConfig {
    pub seconds: i64,
    pub width: u32,
    pub height: u32,
    pub bitrate_bps: u32,
}

fn export_canvas(width: u32, height: u32) -> Canvas {
    Canvas {
        width,
        height,
        fps: 60,
        aspect: "16:9".into(),
        background: Background {
            kind: BackgroundKind::Gradient,
            angle_deg: 135,
            stops: vec!["#131b2e".into(), "#090d17".into()],
        },
        padding_ratio: 0.06,
        corner_radius_px: 16.0,
        shadow_intensity: 0.35,
    }
}

/// One decoded NV12 frame in flight (bounded channel payload).
struct Nv12InFlight {
    index: usize,
    pts_us: i64,
    frame: DecodedFrame,
}

/// One composed + GPU-packed NV12 frame ready for the encoder.
struct Nv12Out {
    index: usize,
    pts_us: i64,
    nv12: Vec<u8>,
}

struct EncodeThreadOutcome {
    written: usize,
    ssim_frame0: f64,
    encoder_backend: String,
    setup_secs: f64,
    encode_active_secs: f64,
    finalize_secs: f64,
    ssim_secs: f64,
}

/// Pipeline capacity per stage (bounded backpressure ≈ 4 frames).
const PIPELINE_DEPTH: usize = 4;
/// Pipeline stall watchdog: no output for this long = fail fast.
const STALL_TIMEOUT_SECS: u64 = 120;

/// Exports the first `config.seconds` of `source` through the 3-stage
/// pipelined composer (identity zoom, GPU NV12 packing) into an H.264 MP4.
pub fn export_segment(
    source: &Path,
    out: &Path,
    config: ExportConfig,
) -> Result<ExportResult, ExportError> {
    let fps = 60_u32;
    let total_frames = (config.seconds * fps as i64).max(0) as usize;
    let pts_step_us = 1_000_000 / fps.max(1) as i64;
    let canvas = export_canvas(config.width, config.height);

    let (frame_tx, frame_rx) = sync_channel::<Nv12InFlight>(PIPELINE_DEPTH);
    let (nv12_tx, nv12_rx) = sync_channel::<Nv12Out>(PIPELINE_DEPTH);
    let (recycle_tx, recycle_rx) = sync_channel::<Vec<u8>>(PIPELINE_DEPTH + 4);

    // ── Stage 1 (decode MTA thread): sequential hw decode → NV12 in flight ──
    let source_buf = source.to_path_buf();
    let decode_thread = std::thread::spawn(move || -> Result<f64, String> {
        let mut decoder = open_decoder(&source_buf).map_err(|e| format!("open decoder: {e}"))?;
        let mut decode_active_secs = 0.0_f64;
        for index in 0..total_frames {
            let pts_us = (index as i64) * pts_step_us;
            let t0 = Instant::now();
            let frame = match decoder.read_sequential() {
                Ok(Some(frame)) => frame,
                Ok(None) => break,
                Err(e) => return Err(format!("decode frame {index}: {e}")),
            };
            decode_active_secs += t0.elapsed().as_secs_f64();
            if frame_tx
                .send(Nv12InFlight {
                    index,
                    pts_us,
                    frame,
                })
                .is_err()
            {
                break;
            }
        }
        Ok(decode_active_secs)
    });

    // ── Stage 2 (GPU thread): compose + BT.709 NV12 pack + ring readback ────
    let gpu_width = config.width;
    let gpu_height = config.height;
    let gpu_thread = std::thread::spawn(move || -> Result<f64, String> {
        let mut composer = FrameComposer::new_headless().map_err(|e| format!("composer: {e}"))?;
        let mut pipeline =
            OffscreenNv12Pipeline::<(usize, i64)>::new(&composer, gpu_width, gpu_height)
                .map_err(|e| format!("nv12 pipeline: {e}"))?;
        let mut gpu_active_secs = 0.0_f64;
        let mut disconnected = false;

        for nv12_in in frame_rx.iter() {
            let nv12 = Nv12Frame {
                width: nv12_in.frame.width,
                height: nv12_in.frame.height,
                y: &nv12_in.frame.y,
                y_stride: nv12_in.frame.y_stride,
                uv: &nv12_in.frame.uv,
                uv_stride: nv12_in.frame.uv_stride,
            };
            let input = FrameInput {
                canvas: &canvas,
                video: Some(nv12),
                zoom: ZoomState::default(),
                cursor: None,
                webcam: None,
            };
            let reuse = recycle_rx.try_recv().ok();
            let t0 = Instant::now();
            let ready = pipeline
                .submit_into(
                    &mut composer,
                    &input,
                    (nv12_in.index, nv12_in.pts_us),
                    reuse,
                )
                .map_err(|e| format!("gpu frame {}: {e}", nv12_in.index))?;
            gpu_active_secs += t0.elapsed().as_secs_f64();
            if let Some(((index, pts_us), nv12_bytes)) = ready
                && nv12_tx
                    .send(Nv12Out {
                        index,
                        pts_us,
                        nv12: nv12_bytes,
                    })
                    .is_err()
            {
                disconnected = true;
                break;
            }
        }

        if !disconnected {
            loop {
                let reuse = recycle_rx.try_recv().ok();
                let t0 = Instant::now();
                let next = pipeline
                    .drain_next_into(&composer, reuse)
                    .map_err(|e| format!("gpu drain: {e}"))?;
                gpu_active_secs += t0.elapsed().as_secs_f64();
                let Some(((index, pts_us), nv12_bytes)) = next else {
                    break;
                };
                if nv12_tx
                    .send(Nv12Out {
                        index,
                        pts_us,
                        nv12: nv12_bytes,
                    })
                    .is_err()
                {
                    break;
                }
            }
        }
        Ok(gpu_active_secs)
    });

    // ── Stage 3 (encode MTA thread): NV12 → MF hw H.264 → MP4 + SSIM ────────
    let out_buf = out.to_path_buf();
    let enc_width = config.width;
    let enc_height = config.height;
    let encoder_config = EncoderConfig {
        width: config.width,
        height: config.height,
        fps,
        bitrate_bps: config.bitrate_bps,
    };
    let encode_thread = std::thread::spawn(move || -> Result<EncodeThreadOutcome, String> {
        let t_setup = Instant::now();
        let mut encoder = WinMfEncoder::create(&out_buf, encoder_config)
            .map_err(|e| format!("MF encoder: {e}"))?;
        let encoder_backend = encoder.backend_label().to_string();
        let setup_secs = t_setup.elapsed().as_secs_f64();

        let mut ref_nv12: Option<Vec<u8>> = None;
        let mut written = 0_usize;
        let mut encode_active_secs = 0.0_f64;
        let y_bytes = enc_width as usize * enc_height as usize;

        while written < total_frames {
            let nv12_out = match nv12_rx.recv_timeout(Duration::from_secs(STALL_TIMEOUT_SECS)) {
                Ok(out) => out,
                Err(RecvTimeoutError::Timeout) => {
                    return Err("pipeline stalled > 120 s".into());
                }
                Err(RecvTimeoutError::Disconnected) => break,
            };
            if nv12_out.index == 0 {
                ref_nv12 = Some(nv12_out.nv12[..y_bytes].to_vec());
            }
            let t0 = Instant::now();
            encoder
                .write_frame(nv12_out.pts_us, &nv12_out.nv12)
                .map_err(|e| format!("encode frame {}: {e}", nv12_out.index))?;
            encode_active_secs += t0.elapsed().as_secs_f64();
            written += 1;
            let _ = recycle_tx.try_send(nv12_out.nv12);
        }
        drop(nv12_rx);

        let t_fin = Instant::now();
        Box::new(encoder)
            .finalize()
            .map_err(|e| format!("encoder finalize: {e}"))?;
        let finalize_secs = t_fin.elapsed().as_secs_f64();

        let t_ssim = Instant::now();
        let ssim_frame0 = match (
            ref_nv12,
            decoded_frame0_luma(&out_buf, enc_width, enc_height),
        ) {
            (Some(reference), Some(exported)) => {
                let reference_f32: Vec<f32> = reference.iter().map(|b| *b as f32).collect();
                let exported_f32: Vec<f32> = exported.iter().map(|b| *b as f32).collect();
                lumen_media::ssim(
                    &reference_f32,
                    &exported_f32,
                    enc_width as usize,
                    enc_height as usize,
                )
                .unwrap_or(0.0)
            }
            _ => 0.0,
        };
        let ssim_secs = t_ssim.elapsed().as_secs_f64();

        Ok(EncodeThreadOutcome {
            written,
            ssim_frame0,
            encoder_backend,
            setup_secs,
            encode_active_secs,
            finalize_secs,
            ssim_secs,
        })
    });

    let encode_res = encode_thread
        .join()
        .map_err(|_| ExportError::Failed("encode thread panicked".into()))?;
    let gpu_res = gpu_thread
        .join()
        .map_err(|_| ExportError::Failed("gpu thread panicked".into()))?;
    let decode_res = decode_thread
        .join()
        .map_err(|_| ExportError::Failed("decode thread panicked".into()))?;

    let enc = encode_res.map_err(ExportError::Failed)?;
    let gpu_active_secs = gpu_res.map_err(ExportError::Failed)?;
    let decode_active_secs = decode_res.map_err(ExportError::Failed)?;

    Ok(ExportResult {
        path: out.to_path_buf(),
        frames: enc.written,
        duration_us: enc.written as i64 * pts_step_us,
        ssim_frame0: enc.ssim_frame0,
        encoder_backend: enc.encoder_backend,
        timings: ExportStageTimings {
            setup_secs: enc.setup_secs,
            decode_active_secs,
            gpu_active_secs,
            encode_active_secs: enc.encode_active_secs,
            finalize_secs: enc.finalize_secs,
            ssim_secs: enc.ssim_secs,
        },
    })
}

pub(crate) fn decoded_frame0_luma(path: &Path, width: u32, height: u32) -> Option<Vec<u8>> {
    let mut decoder = open_decoder(path).ok()?;
    let frame = decoder.read_sequential().ok()??;
    if frame.width != width || frame.height != height {
        return None;
    }
    let stride = frame.y_stride as usize;
    let mut compact = Vec::with_capacity((width * height) as usize);
    for row in 0..height as usize {
        let start = row * stride;
        compact.extend_from_slice(&frame.y[start..start + width as usize]);
    }
    Some(compact)
}
