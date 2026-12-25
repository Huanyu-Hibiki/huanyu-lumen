//! Synchronized optional camera decode + portrait matte helper for export.

use std::path::{Path, PathBuf};

use lumen_ir::{MaterialKind, ProjectIr};
use lumen_media::{AlphaMatte, DecodedFrame, PortraitMatteSeam, open_default_matting};

use crate::export_project::DecodeCursor;

pub(crate) fn camera_material_path(project_root: &Path, ir: &ProjectIr) -> Option<PathBuf> {
    let mat = ir
        .materials
        .values()
        .find(|m| m.kind == MaterialKind::CameraVideo)?;
    let path = project_root.join(&mat.rel_path);
    path.is_file().then_some(path)
}

pub(crate) struct CameraExportState {
    cursor: DecodeCursor,
    matte_engine: Option<Box<dyn PortraitMatteSeam>>,
    last_pts: Option<i64>,
    last_matte: Option<AlphaMatte>,
}

impl CameraExportState {
    pub(crate) fn open(path: &Path, fps: u32) -> Option<Self> {
        let cursor = DecodeCursor::open(path, fps).ok()?;
        Some(Self {
            cursor,
            matte_engine: None,
            last_pts: None,
            last_matte: None,
        })
    }

    pub(crate) fn sample(
        &mut self,
        source_us: i64,
        cutout: bool,
    ) -> (Option<DecodedFrame>, Option<AlphaMatte>) {
        let Ok(Some(frame)) = self.cursor.frame_at(source_us) else {
            return (None, None);
        };
        let matte = if cutout {
            if self.last_pts != Some(frame.pts_us) || self.last_matte.is_none() {
                let eng = self.matte_engine.get_or_insert_with(open_default_matting);
                self.last_matte = eng.compute_matte(&frame).ok();
                self.last_pts = Some(frame.pts_us);
            }
            self.last_matte.clone()
        } else {
            None
        };
        (Some(frame), matte)
    }
}

pub(crate) fn as_nv12_frame(frame: &DecodedFrame) -> lumen_render::Nv12Frame<'_> {
    lumen_render::Nv12Frame {
        width: frame.width,
        height: frame.height,
        y: &frame.y,
        y_stride: frame.y_stride,
        uv: &frame.uv,
        uv_stride: frame.uv_stride,
    }
}

pub(crate) fn camera_layout_and_flag(
    eval_cam: Option<lumen_ir::EvaluatedCamera>,
) -> (&'static str, bool) {
    match eval_cam {
        Some(c) if c.split_top => ("split_top", true),
        Some(c) if c.layout.size >= 0.999 && c.layout.margin <= 0.001 => ("fullscreen", true),
        Some(_) => ("pip_auto_avoid", true),
        None => ("hidden", false),
    }
}

pub(crate) fn screen_video_aspect(ir: &ProjectIr, screen_id: &str) -> f32 {
    ir.materials
        .get(screen_id)
        .and_then(|m| Some(m.width? as f32 / m.height?.max(1) as f32))
        .filter(|a| a.is_finite() && *a > 0.0)
        .unwrap_or(16.0 / 9.0)
}

pub(crate) fn default_export_canvas(width: u32, height: u32) -> lumen_ir::Canvas {
    lumen_ir::Canvas {
        width,
        height,
        fps: 60,
        aspect: "16:9".into(),
        background: lumen_ir::Background {
            kind: lumen_ir::BackgroundKind::Gradient,
            angle_deg: 135,
            stops: vec!["#131b2e".into(), "#090d17".into()],
        },
        padding_ratio: 0.06,
        corner_radius_px: 16.0,
        shadow_intensity: 0.35,
        framing_mode: None,
    }
}

pub(crate) fn decoded_frame0_luma(path: &Path, width: u32, height: u32) -> Option<Vec<u8>> {
    let mut decoder = lumen_media::open_decoder(path).ok()?;
    let frame = decoder.read_sequential().ok()??;
    if frame.width != width || frame.height != height {
        return None;
    }
    let stride = frame.y_stride as usize;
    let w = width as usize;
    let mut compact = Vec::with_capacity(w * height as usize);
    for row in 0..height as usize {
        let start = row * stride;
        compact.extend_from_slice(frame.y.get(start..start + w)?);
    }
    Some(compact)
}
