//! IR-driven hardware export facade (M1-4 slice 4): builds the frame
//! schedule from `ProjectIr` (`eval_zoom` / `eval_camera` /
//! `project_timeline_to_source`) and runs it on the shared 3-thread GPU NV12
//! pipeline in [`crate::export_service::run_export_pipeline`].

use std::path::{Path, PathBuf};

use lumen_ir::{
    CursorTrack, EvaluatedZoom, MaterialKind, ProjectIr, ReframeSampler, TimeUs, ViewportCrop,
    eval_camera, eval_reframe_viewport, eval_zoom, project_timeline_to_source,
    resolve_stage_layout, timeline_duration,
};
use lumen_media::color::rgba_to_nv12;
use lumen_media::{DecodedFrame, FrameDecoder, open_decoder};
use lumen_render::{
    CursorOverlay, FrameComposer, FrameInput, OffscreenHeadlessHost, SurfaceHost, WebcamOverlay,
    ZoomState,
};

use crate::export_camera::{camera_layout_and_flag, screen_video_aspect};
use crate::export_service::{ExportError, ExportResult, run_export_pipeline};

const JUMP_SEEK_THRESHOLD_US: i64 = 1_500_000;

/// Shared decode cursor so export and preview reference select identical frames.
pub(crate) struct DecodeCursor {
    decoder: Box<dyn FrameDecoder>,
    last: Option<DecodedFrame>,
    half_frame_us: i64,
}

impl DecodeCursor {
    pub(crate) fn open(path: &Path, fps: u32) -> Result<Self, ExportError> {
        let decoder = open_decoder(path).map_err(|e| ExportError::Failed(format!("open: {e}")))?;
        Ok(Self {
            decoder,
            last: None,
            half_frame_us: 500_000 / i64::from(fps.max(1)),
        })
    }

    pub(crate) fn frame_at(&mut self, source_us: i64) -> Result<Option<DecodedFrame>, ExportError> {
        let need_seek = match &self.last {
            None => true,
            Some(prev) => {
                source_us < prev.pts_us - self.half_frame_us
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
            if prev.pts_us >= source_us - self.half_frame_us {
                break;
            }
            let prev_pts = prev.pts_us;
            match self.decoder.read_sequential() {
                Ok(Some(next)) => {
                    if next.pts_us <= prev_pts {
                        break;
                    }
                    self.last = Some(next);
                }
                Ok(None) => return Ok(None),
                Err(e) => return Err(ExportError::Failed(format!("read {source_us}: {e}"))),
            }
        }
        Ok(self.last.clone())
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
        mirror: c.mirror,
        circular: c.circular,
        split_top: c.split_top,
    }
}

fn load_cursor_track(project_root: &Path, ir: &ProjectIr) -> CursorTrack {
    std::fs::read(project_root.join(&ir.telemetry.input))
        .map(|b| CursorTrack::parse_jsonl(&b))
        .unwrap_or_default()
}

fn origin_us_for(ir: &ProjectIr, kind: MaterialKind) -> i64 {
    ir.materials
        .values()
        .find(|m| m.kind == kind)
        .map_or(0_i64, |m| m.origin_us.0)
}

fn sample_cursor_overlay(
    track: &CursorTrack,
    ir: &ProjectIr,
    screen_origin_us: i64,
    source_us: i64,
) -> Option<CursorOverlay> {
    track
        .sample_at(source_us.saturating_add(screen_origin_us), &ir.cursor)
        .map(|c| CursorOverlay {
            u: c.u,
            v: c.v,
            style: ir.cursor,
            ripple: c.ripple,
        })
}

/// Renders one composed RGBA frame at `timeline_us` through the same decode
/// cursor and composer graph used by [`export_project`] — the shared base of
/// preview references and `lumen frame`.
pub fn render_frame_rgba_at(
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
    let mut cursor = DecodeCursor::open(&screen_path, ir.canvas.fps.max(1))?;
    let frame = cursor
        .frame_at(source_us)?
        .ok_or_else(|| ExportError::Failed(format!("no frame at source {source_us}us")))?;
    let mut composer =
        FrameComposer::new_headless().map_err(|e| ExportError::Failed(format!("composer: {e}")))?;
    let (w, h) = (ir.canvas.width, ir.canvas.height);
    let mut host = OffscreenHeadlessHost::new(w, h);
    let nv12 = crate::export_camera::as_nv12_frame(&frame);
    let zoom = if apply_edits {
        to_zoom_state(eval_zoom(ir, &screen_id, TimeUs(source_us)))
    } else {
        ZoomState::default()
    };
    let camera_path = crate::export_camera::camera_material_path(project_root, ir);
    let has_camera_file = camera_path.as_ref().is_some_and(|p| p.is_file());
    let mut eval_cam = if apply_edits {
        eval_camera(ir, TimeUs(timeline_us)).filter(|c| !c.split_top || has_camera_file)
    } else {
        None
    };
    let (cam_frame, cam_matte) = match (
        eval_cam,
        camera_path
            .as_deref()
            .and_then(|p| crate::export_camera::CameraExportState::open(p, ir.canvas.fps.max(1))),
    ) {
        (Some(c), Some(mut state)) => {
            let delta = origin_us_for(ir, MaterialKind::ScreenVideo)
                .saturating_sub(origin_us_for(ir, MaterialKind::CameraVideo));
            state.sample(c.source_us.0.saturating_add(delta).max(0), c.cutout)
        }
        _ => (None, None),
    };
    if eval_cam.is_some_and(|c| c.split_top) && cam_frame.is_none() {
        eval_cam = None;
    }
    let webcam = eval_cam.map(to_webcam_overlay);
    let cursor_track = load_cursor_track(project_root, ir);
    let video_aspect = frame.width as f32 / frame.height.max(1) as f32;
    let (cam_layout, has_cam) = camera_layout_and_flag(eval_cam);
    let stage = resolve_stage_layout(&ir.canvas, video_aspect, cam_layout, has_cam);
    let viewport = if apply_edits {
        eval_reframe_viewport(
            ir,
            &cursor_track,
            &screen_id,
            TimeUs(source_us),
            video_aspect,
            &stage,
        )
    } else {
        ViewportCrop::from_zoom_and_layout(
            EvaluatedZoom::IDENTITY,
            &ir.canvas,
            video_aspect,
            &stage,
        )
    };
    let cursor_overlay = if apply_edits {
        sample_cursor_overlay(
            &cursor_track,
            ir,
            origin_us_for(ir, MaterialKind::ScreenVideo),
            source_us,
        )
    } else {
        None
    };
    let camera_video = cam_frame.as_ref().map(crate::export_camera::as_nv12_frame);
    let camera_matte = cam_matte.as_ref().map(|m| lumen_render::AlphaMatteFrame {
        width: m.width,
        height: m.height,
        alpha: &m.alpha,
    });
    let subtitle = if apply_edits {
        lumen_ir::eval_subtitle(ir, TimeUs(timeline_us))
    } else {
        None
    };
    let annotations = if apply_edits {
        lumen_ir::eval_annotations(ir, &screen_id, TimeUs(source_us))
    } else {
        Vec::new()
    };
    let input = FrameInput {
        canvas: &ir.canvas,
        video: Some(nv12),
        zoom,
        viewport: Some(viewport),
        cursor: cursor_overlay,
        webcam,
        camera_video,
        camera_matte,
        annotations: &annotations,
        subtitle,
    };
    host.render_frame(&mut composer, &input)
        .map_err(|e| ExportError::Failed(format!("render preview: {e}")))?;
    host.readback_rgba()
        .map_err(|e| ExportError::Failed(format!("readback preview: {e}")))
}

/// Renders one preview-reference luma plane at `timeline_us`: the RGBA compose
/// above folded to the NV12 luma plane the SSIM gates compare.
pub fn render_preview_luma_at(
    project_root: &Path,
    ir: &ProjectIr,
    timeline_us: i64,
    apply_edits: bool,
) -> Result<Vec<u8>, ExportError> {
    let (w, h) = (ir.canvas.width, ir.canvas.height);
    let rgba = render_frame_rgba_at(project_root, ir, timeline_us, apply_edits)?;
    let nv12 = rgba_to_nv12(&rgba, w as usize, h as usize);
    Ok(nv12[..(w as usize * h as usize)].to_vec())
}

/// Exports `ir` across its full edited `timeline_duration(ir)`.
pub fn export_project(
    project_root: &Path,
    ir: &ProjectIr,
    out: &Path,
    bitrate_bps: u32,
) -> Result<ExportResult, ExportError> {
    let fps = ir.canvas.fps.max(1);
    let total_frames =
        ((timeline_duration(ir).0 as i128 * i128::from(fps)) / 1_000_000).max(0) as usize;
    let (screen_id, screen_path) =
        primary_screen_material(project_root, ir).map_err(ExportError::Failed)?;

    let screen_origin_us = origin_us_for(ir, MaterialKind::ScreenVideo);
    let cam_origin_delta =
        screen_origin_us.saturating_sub(origin_us_for(ir, MaterialKind::CameraVideo));
    let cursor_track = load_cursor_track(project_root, ir);
    let video_aspect = screen_video_aspect(ir, &screen_id);
    let camera_path = crate::export_camera::camera_material_path(project_root, ir);
    let has_camera_file = camera_path.as_ref().is_some_and(|p| p.is_file());
    let mut samplers: Vec<(([u32; 2], lumen_ir::FramingMode), ReframeSampler)> = Vec::new();
    let mut schedule = Vec::with_capacity(total_frames);
    for index in 0..total_frames {
        let timeline_us = (index as i64 * 1_000_000) / i64::from(fps);
        let Some(source_us) = project_timeline_to_source(ir, &screen_id, TimeUs(timeline_us))
        else {
            continue;
        };
        let zoom = to_zoom_state(eval_zoom(ir, &screen_id, source_us));
        let eval_cam =
            eval_camera(ir, TimeUs(timeline_us)).filter(|c| !c.split_top || has_camera_file);
        let (cam_layout, has_cam) = camera_layout_and_flag(eval_cam);
        let stage = resolve_stage_layout(&ir.canvas, video_aspect, cam_layout, has_cam);
        let skey = (
            [
                stage.card_size_uv[0].to_bits(),
                stage.card_size_uv[1].to_bits(),
            ],
            stage.framing_mode,
        );
        let sampler = match samplers.iter().position(|(k, _)| *k == skey) {
            Some(pos) => &samplers[pos].1,
            None => {
                let s = ReframeSampler::new(ir, &cursor_track, &screen_id, video_aspect, &stage);
                samplers.push((skey, s));
                &samplers.last().unwrap().1
            }
        };
        let viewport = sampler.eval(ir, &screen_id, source_us);
        let webcam = eval_cam.map(to_webcam_overlay);
        let annotations = lumen_ir::eval_annotations(ir, &screen_id, source_us);
        let subtitle = lumen_ir::eval_subtitle(ir, TimeUs(timeline_us));
        let cursor = sample_cursor_overlay(&cursor_track, ir, screen_origin_us, source_us.0);
        schedule.push(crate::export_service::ExportFrameSpec {
            index,
            pts_us: timeline_us,
            source_us: source_us.0,
            zoom,
            viewport,
            cursor,
            webcam,
            camera_source_us: eval_cam
                .map(|c| c.source_us.0.saturating_add(cam_origin_delta).max(0)),
            camera_cutout: eval_cam.is_some_and(|c| c.cutout),
            annotations,
            subtitle,
        });
    }
    let exported_duration_us = (schedule.len() as i64 * 1_000_000) / i64::from(fps);
    let mixed_audio =
        crate::export_audio::mix_project_audio(project_root, ir, exported_duration_us);
    run_export_pipeline(
        screen_path,
        camera_path,
        out,
        ir.canvas.width,
        ir.canvas.height,
        fps,
        bitrate_bps,
        ir.canvas.clone(),
        schedule,
        mixed_audio,
    )
}

/// Exports `ir` to a palette-optimized animated GIF using a strict-LGPL
/// dynamic FFmpeg binary (`LUMEN_FFMPEG_BIN` / `third_party/ffmpeg/bin` / `PATH`).
pub fn export_project_gif(
    project_root: &Path,
    ir: &ProjectIr,
    out_gif: &Path,
    cfg: lumen_media::GifExportConfig,
) -> Result<ExportResult, ExportError> {
    let ffmpeg = lumen_media::resolve_lgpl_ffmpeg_binary().ok_or_else(|| {
        ExportError::Failed(
            "GIF export requires a strict-LGPL FFmpeg binary (set LUMEN_FFMPEG_BIN or place it in third_party/ffmpeg/bin)".into(),
        )
    })?;
    if let Some(parent) = out_gif.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| ExportError::Failed(format!("create GIF output dir: {e}")))?;
    }
    struct RemoveOnDrop(PathBuf);
    impl Drop for RemoveOnDrop {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    static GIF_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = GIF_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp_mp4 =
        out_gif.with_file_name(format!(".lumen-gif-src-{}-{seq}.mp4", std::process::id()));
    let _cleanup = RemoveOnDrop(tmp_mp4.clone());
    let mut mp4_res = export_project(project_root, ir, &tmp_mp4, 24_000_000)?;
    let exporter = lumen_media::LgplFfmpegGifExporter::new(ffmpeg);
    exporter
        .export_gif(&tmp_mp4, out_gif, cfg)
        .map_err(|e| ExportError::Failed(format!("GIF encode: {e}")))?;
    mp4_res.path = out_gif.to_path_buf();
    mp4_res.has_audio = false;
    Ok(mp4_res)
}
