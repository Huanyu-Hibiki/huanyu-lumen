//! Export service (M1-4 slice 1): same-source hardware export — decode the
//! sample video, compose through the shared FrameComposer (预览 ≡ 导出),
//! encode via Media Foundation H.264, and gate the result with SSIM.

use std::path::Path;

use lumen_ir::{Background, BackgroundKind, Canvas};
use lumen_media::color::rgba_to_nv12;
use lumen_media::{EncoderConfig, FrameDecoder, VideoEncoder, WinMfEncoder, open_decoder};
use lumen_render::{
    FrameComposer, FrameInput, Nv12Frame, OffscreenHeadlessHost, SurfaceHost, ZoomState,
};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ExportError {
    #[error("export failed: {0}")]
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct ExportResult {
    pub path: std::path::PathBuf,
    pub frames: usize,
    pub duration_us: i64,
    /// SSIM (luma, 8×8-window mean) of the exported first frame vs the
    /// composed reference. Gate: ≥ 0.995.
    pub ssim_frame0: f64,
}

#[derive(Debug, Clone)]
pub struct ExportConfig {
    pub seconds: i64,
    pub width: u32,
    pub height: u32,
    pub bitrate_bps: u32,
}

/// Canvas literal for the export target (identity zoom, sample-pack gradient
/// background — same literals the golden tests pin).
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

/// Exports the first `config.seconds` of `source` through the shared
/// composer (identity zoom) into an H.264 MP4 at `out`. Returns the export
/// stats plus the SSIM of the first exported frame vs the composer
/// reference luma (the M1-4 gate metric).
pub fn export_segment(
    source: &Path,
    out: &Path,
    config: ExportConfig,
) -> Result<ExportResult, ExportError> {
    let mut decoder = open_decoder(source).map_err(|e| ExportError::Failed(e.to_string()))?;
    let src_dims = (decoder.info().width, decoder.info().height);
    let fps = 60_u32; // sample contract (manifest screen_fps); DecoderInfo carries no fps yet

    let mut composer =
        FrameComposer::new_headless().map_err(|e| ExportError::Failed(format!("composer: {e}")))?;
    let mut host = OffscreenHeadlessHost::new(config.width, config.height);

    let encoder_config = EncoderConfig {
        width: config.width,
        height: config.height,
        fps,
        bitrate_bps: config.bitrate_bps,
    };
    let mut encoder: Box<dyn VideoEncoder> = Box::new(
        WinMfEncoder::create(out, encoder_config)
            .map_err(|e| ExportError::Failed(format!("MF encoder: {e}")))?,
    );

    let canvas = export_canvas(config.width, config.height);
    let total_frames = (config.seconds * fps as i64).max(0) as usize;
    let pts_step_us = 1_000_000 / fps.max(1) as i64;

    let mut ref_nv12: Option<Vec<u8>> = None;
    let mut written = 0_usize;
    for index in 0..total_frames {
        let Some(src) = decoder
            .read_sequential()
            .map_err(|e| ExportError::Failed(format!("decode frame {index}: {e}")))?
        else {
            break; // source shorter than requested
        };
        let _ = src_dims;
        let pts_us = (index as i64) * pts_step_us;
        let nv12 = Nv12Frame {
            width: src.width,
            height: src.height,
            y: &src.y,
            y_stride: src.y_stride,
            uv: &src.uv,
            uv_stride: src.uv_stride,
        };
        let input = FrameInput {
            canvas: &canvas,
            video: Some(nv12),
            zoom: ZoomState::default(),
            cursor: None,
            webcam: None,
        };
        host.render_frame(&mut composer, &input)
            .map_err(|e| ExportError::Failed(format!("compose frame {index}: {e}")))?;
        let rgba = host
            .readback_rgba()
            .map_err(|e| ExportError::Failed(format!("readback frame {index}: {e}")))?;
        let nv12_out = rgba_to_nv12(&rgba, config.width as usize, config.height as usize);
        if index == 0 {
            let y_bytes = config.width as usize * config.height as usize;
            ref_nv12 = Some(nv12_out[..y_bytes].to_vec());
        }
        encoder
            .write_frame(pts_us, &nv12_out)
            .map_err(|e| ExportError::Failed(format!("encode frame {index}: {e}")))?;
        written += 1;
    }

    encoder
        .finalize()
        .map_err(|e| ExportError::Failed(format!("encoder finalize: {e}")))?;

    // SSIM gate: exported frame-0 luma vs the composed reference luma.
    let ssim_frame0 = match (
        ref_nv12,
        decoded_frame0_luma(out, config.width, config.height),
    ) {
        (Some(reference), Some(exported)) => {
            let reference_f32: Vec<f32> = reference.iter().map(|b| *b as f32).collect();
            let exported_f32: Vec<f32> = exported.iter().map(|b| *b as f32).collect();
            lumen_media::ssim(
                &reference_f32,
                &exported_f32,
                config.width as usize,
                config.height as usize,
            )
            .unwrap_or(0.0)
        }
        _ => 0.0,
    };

    Ok(ExportResult {
        path: out.to_path_buf(),
        frames: written,
        duration_us: written as i64 * pts_step_us,
        ssim_frame0,
    })
}

fn decoded_frame0_luma(path: &Path, width: u32, height: u32) -> Option<Vec<u8>> {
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
