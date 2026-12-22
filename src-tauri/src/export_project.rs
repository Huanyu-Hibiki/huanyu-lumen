//! IR-driven hardware export (M1-4 slice 4): evaluates `eval_zoom` and
//! `eval_camera` along the edited timeline (`project_timeline_to_source`)
//! through the same 3-thread GPU NV12 pipeline as [`crate::export_service`],
//! and exposes [`render_preview_luma_at`] so preview≡export SSIM gates share
//! the exact same decode cursor and `FrameComposer` pass graph.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::time::{Duration, Instant};

use lumen_ir::{
    MaterialKind, ProjectIr, TimeUs, eval_camera, eval_zoom, project_timeline_to_source,
    timeline_duration,
};
use lumen_media::color::rgba_to_nv12;
use lumen_media::{
    DecodedFrame, EncoderConfig, FrameDecoder, VideoEncoder, WinMfEncoder, open_decoder,
};
use lumen_render::{
    FrameComposer, FrameInput, Nv12Frame, OffscreenHeadlessHost, OffscreenNv12Pipeline,
    SurfaceHost, WebcamOverlay, ZoomState,
};

use crate::export_service::{ExportError, ExportResult, ExportStageTimings, decoded_frame0_luma};

const PIPELINE_DEPTH: usize = 4;
const STALL_TIMEOUT_SECS: u64 = 120;
const HALF_FRAME_US: i64 = 8_333;
const JUMP_SEEK_THRESHOLD_US: i64 = 1_500_000;

struct ScheduledFrame {
    index: usize,
    pts_us: i64,
    zoom: ZoomState,
    webcam: Option<WebcamOverlay>,
    frame: DecodedFrame,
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

/// Shared decode cursor so `export_project` and `render_preview_luma_at`
/// select identical source frames across cuts, jumps, and sequential steps.
struct DecodeCursor {
    decoder: Box<dyn FrameDecoder>,
    last: Option<DecodedFrame>,
}

impl DecodeCursor {
    fn open(path: &Path) -> Result<Self, ExportError> {
        let decoder = open_decoder(path).map_err(|e| ExportError::Failed(format!("open: {e}")))?;
        Ok(Self {
            decoder,
            last: None,
        })
    }

    fn frame_at(&mut self, source_us: i64) -> Result<DecodedFrame, ExportError> {
        let need_seek = match &self.last {
            None => true,
            Some(prev) => {
                source_us < prev.pts_us - HALF_FRAME_US
                    || source_us - prev.pts_us > JUMP_SEEK_THRESHOLD_US
            }
        };
        if need_seek {
            let kf = self
                .decoder
                .seek_and_read(source_us)
                .map_err(|e| ExportError::Failed(format!("seek {source_us}: {e}")))?;
            self.last = Some(kf);
        }
        while let Some(prev) = &self.last {
            if prev.pts_us >= source_us - HALF_FRAME_US {
                break;
            }
            match self.decoder.read_sequential() {
                Ok(Some(next)) => self.last = Some(next),
                Ok(None) => break,
                Err(e) => return Err(ExportError::Failed(format!("read {source_us}: {e}"))),
            }
        }
        self.last
            .clone()
            .ok_or_else(|| ExportError::Failed(format!("no frame at source {source_us}us")))
    }
}

fn primary_screen_material(
    project_root: &Path,
    ir: &ProjectIr,
) -> Result<(String, PathBuf), String> {
    let (id, mat) = ir
        .materials
        .iter()
        .find(|(_, m)| m.kind == MaterialKind::ScreenVideo)
        .ok_or_else(|| "project has no screen_video material".to_string())?;
    Ok((id.clone(), project_root.join(&mat.rel_path)))
}

fn to_zoom_state(z: lumen_ir::EvaluatedZoom) -> ZoomState {
    ZoomState {
        center_x: z.center_x,
        center_y: z.center_y,
        scale: z.scale,
    }
}

fn to_webcam_overlay(c: lumen_ir::EvaluatedCamera) -> WebcamOverlay {
    WebcamOverlay {
        preferred: c.preferred,
        dwell_us: c.dwell_us,
        layout: c.layout,
    }
}

/// Renders one preview-reference frame's luma plane (compact `width * height`)
/// at `timeline_us`, using the exact same decode cursor and composer graph.
pub fn render_preview_luma_at(
    project_root: &Path,
    ir: &ProjectIr,
    timeline_us: i64,
    apply_edits: bool,
) -> Result<Vec<u8>, ExportError> {
    let (screen_id, screen_path) =
        primary_screen_material(project_root, ir).map_err(ExportError::Failed)?;
    let source_us = project_timeline_to_source(ir, &screen_id, TimeUs(timeline_us))
        .ok_or_else(|| ExportError::Failed(format!("timeline {timeline_us}us outside main track")))?
        .0;
    let mut cursor = DecodeCursor::open(&screen_path)?;
    let frame = cursor.frame_at(source_us)?;
    let mut composer =
        FrameComposer::new_headless().map_err(|e| ExportError::Failed(format!("composer: {e}")))?;
    let (w, h) = (ir.canvas.width, ir.canvas.height);
    let mut host = OffscreenHeadlessHost::new(w, h);
    let nv12 = Nv12Frame {
        width: frame.width,
        height: frame.height,
        y: &frame.y,
        y_stride: frame.y_stride,
        uv: &frame.uv,
        uv_stride: frame.uv_stride,
    };
    let zoom = if apply_edits {
        to_zoom_state(eval_zoom(ir, &screen_id, TimeUs(source_us)))
    } else {
        ZoomState::default()
    };
    let webcam = if apply_edits {
        eval_camera(ir, TimeUs(timeline_us)).map(to_webcam_overlay)
    } else {
        None
    };
    let input = FrameInput {
        canvas: &ir.canvas,
        video: Some(nv12),
        zoom,
        cursor: None,
        webcam,
    };
    host.render_frame(&mut composer, &input)
        .map_err(|e| ExportError::Failed(format!("render preview: {e}")))?;
    let rgba = host
        .readback_rgba()
        .map_err(|e| ExportError::Failed(format!("readback preview: {e}")))?;
    let nv12_out = rgba_to_nv12(&rgba, w as usize, h as usize);
    Ok(nv12_out[..(w as usize * h as usize)].to_vec())
}

/// Exports `ir` across its full edited `timeline_duration(ir)` using the
/// 3-thread GPU NV12 pipeline and MF hardware H.264 encoder.
pub fn export_project(
    project_root: &Path,
    ir: &ProjectIr,
    out: &Path,
    bitrate_bps: u32,
) -> Result<ExportResult, ExportError> {
    let fps = ir.canvas.fps.max(1);
    let pts_step_us = 1_000_000 / fps as i64;
    let total_frames = (timeline_duration(ir).0 / pts_step_us).max(0) as usize;
    let (screen_id, screen_path) =
        primary_screen_material(project_root, ir).map_err(ExportError::Failed)?;
    let (width, height) = (ir.canvas.width, ir.canvas.height);
    let canvas = ir.canvas.clone();

    let mut schedule = Vec::with_capacity(total_frames);
    for index in 0..total_frames {
        let timeline_us = index as i64 * pts_step_us;
        let Some(source_us) = project_timeline_to_source(ir, &screen_id, TimeUs(timeline_us))
        else {
            continue;
        };
        let zoom = to_zoom_state(eval_zoom(ir, &screen_id, source_us));
        let webcam = eval_camera(ir, TimeUs(timeline_us)).map(to_webcam_overlay);
        schedule.push((index, timeline_us, source_us.0, zoom, webcam));
    }
    let scheduled_count = schedule.len();

    let (frame_tx, frame_rx) = sync_channel::<ScheduledFrame>(PIPELINE_DEPTH);
    let (nv12_tx, nv12_rx) = sync_channel::<Nv12Out>(PIPELINE_DEPTH);
    let (recycle_tx, recycle_rx) = sync_channel::<Vec<u8>>(PIPELINE_DEPTH + 4);

    let decode_thread = std::thread::spawn(move || -> Result<f64, String> {
        let mut cursor = DecodeCursor::open(&screen_path).map_err(|e| e.to_string())?;
        let mut active = 0.0_f64;
        for (index, pts_us, source_us, zoom, webcam) in schedule {
            let t0 = Instant::now();
            let frame = cursor.frame_at(source_us).map_err(|e| e.to_string())?;
            active += t0.elapsed().as_secs_f64();
            if frame_tx
                .send(ScheduledFrame {
                    index,
                    pts_us,
                    zoom,
                    webcam,
                    frame,
                })
                .is_err()
            {
                break;
            }
        }
        Ok(active)
    });

    let gpu_thread = std::thread::spawn(move || -> Result<f64, String> {
        let mut composer = FrameComposer::new_headless().map_err(|e| format!("composer: {e}"))?;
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
            let input = FrameInput {
                canvas: &canvas,
                video: Some(nv12),
                zoom: item.zoom,
                cursor: None,
                webcam: item.webcam,
            };
            let reuse = recycle_rx.try_recv().ok();
            let t0 = Instant::now();
            let ready = pipeline
                .submit_into(&mut composer, &input, (item.index, item.pts_us), reuse)
                .map_err(|e| format!("gpu frame {}: {e}", item.index))?;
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
    });

    let out_buf = out.to_path_buf();
    let encoder_config = EncoderConfig {
        width,
        height,
        fps,
        bitrate_bps,
    };
    let encode_thread = std::thread::spawn(move || -> Result<EncodeOutcome, String> {
        let t_setup = Instant::now();
        let mut encoder = WinMfEncoder::create(&out_buf, encoder_config)
            .map_err(|e| format!("MF encoder: {e}"))?;
        let encoder_backend = encoder.backend_label().to_string();
        let setup_secs = t_setup.elapsed().as_secs_f64();

        let mut ref_y: Option<Vec<u8>> = None;
        let mut written = 0_usize;
        let mut active = 0.0_f64;
        let y_bytes = width as usize * height as usize;
        while written < scheduled_count {
            let item = match nv12_rx.recv_timeout(Duration::from_secs(STALL_TIMEOUT_SECS)) {
                Ok(v) => v,
                Err(RecvTimeoutError::Timeout) => return Err("pipeline stalled > 120 s".into()),
                Err(RecvTimeoutError::Disconnected) => break,
            };
            if item.index == 0 {
                ref_y = Some(item.nv12[..y_bytes].to_vec());
            }
            let t0 = Instant::now();
            encoder
                .write_frame(item.pts_us, &item.nv12)
                .map_err(|e| format!("encode frame {}: {e}", item.index))?;
            active += t0.elapsed().as_secs_f64();
            written += 1;
            let _ = recycle_tx.try_send(item.nv12);
        }
        drop(nv12_rx);

        let t_fin = Instant::now();
        Box::new(encoder)
            .finalize()
            .map_err(|e| format!("encoder finalize: {e}"))?;
        let finalize_secs = t_fin.elapsed().as_secs_f64();

        let t_ssim = Instant::now();
        let ssim_frame0 = match (ref_y, decoded_frame0_luma(&out_buf, width, height)) {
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
    let enc = enc_res.map_err(ExportError::Failed)?;
    let gpu_active_secs = gpu_res.map_err(ExportError::Failed)?;
    let decode_active_secs = dec_res.map_err(ExportError::Failed)?;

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
