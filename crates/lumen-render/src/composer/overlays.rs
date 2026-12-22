//! §6.2 pass 3–4 encoding (composited cursor + webcam PiP). Child module of
//! `composer` so the GPU context fields stay private to the composer family.

use super::{FormatResources, FrameComposer};
use crate::color::srgb_to_linear;
use crate::geometry::card_rect_uv;
use crate::uniforms::{OverlayUniforms, WEBCAM_PLACEHOLDER_SRGB};
use crate::{CursorOverlay, Nv12Frame, RenderError, WebcamOverlay, ZoomState};
use lumen_ir::{Canvas, NormRect, solve_webcam_corner};

impl FrameComposer {
    /// §6.2 pass 3: vector cursor disc + outline + click ripple, mapped from
    /// source UV through the spring camera into card space, clipped to the
    /// card. Visible cursors without a decoded frame are skipped (nothing to
    /// hover yet).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn encode_cursor(
        &self,
        res: &FormatResources,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        width: u32,
        height: u32,
        canvas: &Canvas,
        zoom: ZoomState,
        video: &Nv12Frame,
        cursor: &CursorOverlay,
    ) -> Result<(), RenderError> {
        let (origin, size) = card_rect_uv(
            width,
            height,
            canvas.padding_ratio,
            video.width as f32 / video.height as f32,
        );
        let uv_card_x = (cursor.u - zoom.center_x) * zoom.scale + 0.5;
        let uv_card_y = (cursor.v - zoom.center_y) * zoom.scale + 0.5;
        let px_x = (origin[0] + uv_card_x * size[0]) * width as f32;
        let px_y = (origin[1] + uv_card_y * size[1]) * height as f32;
        let ripple = match cursor.ripple {
            Some(p) if cursor.style.click_ripple && (0.0..=1.0).contains(&p) => p,
            _ => -1.0,
        };
        let uniform = OverlayUniforms {
            frame: [width as f32, height as f32, canvas.corner_radius_px, ripple],
            rect: [px_x, px_y, cursor.style.size_scale, 0.0],
            aux: [origin[0], origin[1], size[0], size[1]],
        };
        self.queue
            .write_buffer(&self.cursor_uniform, 0, bytemuck::bytes_of(&uniform));
        overlay_pass(
            encoder,
            view,
            "lumen-render.cursor.pass",
            &res.cursor_pipeline,
            &res.cursor_bind,
        );
        Ok(())
    }

    /// §6.2 pass 4: webcam PiP with IR-truth corner avoidance
    /// (`solve_webcam_corner`, dwell hysteresis + 10×focus/2×subtitle scoring).
    /// Filled with a placeholder colour until real camera frames arrive.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn encode_webcam(
        &self,
        res: &FormatResources,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        width: u32,
        height: u32,
        canvas: &Canvas,
        zoom: ZoomState,
        video: &Nv12Frame,
        webcam: &WebcamOverlay,
    ) -> Result<(), RenderError> {
        // Unzoomed full-frame view is not a localized obstruction, so keep the
        // preferred corner instead of colliding with the subtitle band every frame.
        let s = zoom.scale.max(1e-6);
        let focus = if zoom.scale <= 1.0 + 1e-4 {
            NormRect {
                x: 0.0,
                y: 0.0,
                w: 0.0,
                h: 0.0,
            }
        } else {
            NormRect {
                x: zoom.center_x - 0.5 / s,
                y: zoom.center_y - 0.5 / s,
                w: 1.0 / s,
                h: 1.0 / s,
            }
        };
        let corner = solve_webcam_corner(focus, &webcam.layout, webcam.preferred, webcam.dwell_us);
        let rect = webcam.layout.corner_rect(corner);
        // PipLayout lives in *source screen* space; the pip renders on the
        // card, so map the rect through the card box.
        let (origin, size) = card_rect_uv(
            width,
            height,
            canvas.padding_ratio,
            video.width as f32 / video.height as f32,
        );
        let pip_uv = [
            origin[0] + rect.x * size[0],
            origin[1] + rect.y * size[1],
            rect.w * size[0],
            rect.h * size[1],
        ];
        let uniform = OverlayUniforms {
            frame: [width as f32, height as f32, canvas.corner_radius_px, 0.0],
            rect: pip_uv,
            aux: [
                srgb_to_linear(f32::from(WEBCAM_PLACEHOLDER_SRGB[0]) / 255.0),
                srgb_to_linear(f32::from(WEBCAM_PLACEHOLDER_SRGB[1]) / 255.0),
                srgb_to_linear(f32::from(WEBCAM_PLACEHOLDER_SRGB[2]) / 255.0),
                0.0,
            ],
        };
        self.queue
            .write_buffer(&self.webcam_uniform, 0, bytemuck::bytes_of(&uniform));
        overlay_pass(
            encoder,
            view,
            "lumen-render.webcam.pass",
            &res.webcam_pipeline,
            &res.webcam_bind,
        );
        Ok(())
    }
}

/// Shared shape of passes 3–4: full-screen triangle, load, premultiplied over.
fn overlay_pass(
    encoder: &mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    label: &'static str,
    pipeline: &wgpu::RenderPipeline,
    bind: &wgpu::BindGroup,
) {
    let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Load,
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
    });
    rpass.set_pipeline(pipeline);
    rpass.set_bind_group(0, bind, &[]);
    rpass.draw(0..3, 0..1);
    drop(rpass);
}
