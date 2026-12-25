//! §6.2 pass 3 encoding (composited cursor + ripple). Child module of
//! `composer` so the GPU context fields stay private to the composer family.

use super::{FormatResources, FrameComposer};
use crate::uniforms::OverlayUniforms;
use crate::{CursorOverlay, RenderError};
use lumen_ir::{Canvas, StageLayout, ViewportCrop};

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
        stage: &StageLayout,
        vp: ViewportCrop,
        cursor: &CursorOverlay,
    ) -> Result<(), RenderError> {
        let origin = stage.card_origin_uv;
        let size = stage.card_size_uv;
        let (uv_card_x, uv_card_y) = vp.source_uv_to_card_uv(cursor.u, cursor.v);
        let px_x = (origin[0] + uv_card_x * size[0]) * width as f32;
        let px_y = (origin[1] + uv_card_y * size[1]) * height as f32;
        let ripple = match cursor.ripple {
            Some(p) if cursor.style.click_ripple && (0.0..=1.0).contains(&p) => p,
            _ => -1.0,
        };
        let corner_radius = if stage.split_webcam_rect_uv.is_some() {
            0.0
        } else {
            canvas.corner_radius_px
        };
        let uniform = OverlayUniforms {
            frame: [width as f32, height as f32, corner_radius, ripple],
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
}

/// Shared shape of passes 3–4: full-screen triangle, load, premultiplied over.
pub(super) fn overlay_pass(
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
