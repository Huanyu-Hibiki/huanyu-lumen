//! §6.2 pass 1–2 encoding (stage background + main-screen card) plus the
//! NV12 texture cache. Child module of `composer` so the GPU context fields
//! stay private to the composer family.

use super::video_planes::validate_nv12;
use super::{FormatResources, FrameComposer};
use crate::color::parse_stop_linear;
use crate::geometry::card_rect_uv;
use crate::uniforms::{BgUniforms, CardUniforms};
use crate::{FrameInput, Nv12Frame, RenderError, ZoomState};
use lumen_ir::Canvas;

impl FrameComposer {
    /// Encodes the §6.2 pass sequence onto `view` inside a caller-owned
    /// command encoder (shared by live preview and GPU NV12 export).
    pub(crate) fn encode_compose_passes(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        width: u32,
        height: u32,
        input: &FrameInput,
        format: wgpu::TextureFormat,
    ) -> Result<(), RenderError> {
        self.ensure_pipelines(format);
        let zc_dims = if input.video.is_none() {
            self.video_planes
                .as_ref()
                .filter(|p| p.zero_copy)
                .map(|p| (p.width, p.height))
        } else {
            None
        };
        if let Some(video) = &input.video {
            validate_nv12(video)?;
            self.ensure_video_textures(video.width, video.height, format);
        } else if zc_dims.is_some() {
            self.ensure_video_bind(format);
        }
        let res = self
            .pass_resources
            .get(&format)
            .expect("pass resources ensured above");
        self.encode_background(res, encoder, view, width, height, input.canvas)?;
        let active_dims = input
            .video
            .as_ref()
            .map(|v| (v.width, v.height))
            .or(zc_dims);
        if let Some((vw, vh)) = active_dims {
            let dummy = Nv12Frame {
                width: vw,
                height: vh,
                y: &[],
                y_stride: vw,
                uv: &[],
                uv_stride: vw,
            };
            let video = input.video.as_ref().unwrap_or(&dummy);
            let upload = input.video.is_some();
            self.encode_main_screen(
                res,
                encoder,
                view,
                width,
                height,
                input.canvas,
                input.zoom,
                format,
                video,
                upload,
            )?;
            if let Some(cursor) = &input.cursor
                && cursor.style.visible
            {
                self.encode_cursor(
                    res,
                    encoder,
                    view,
                    width,
                    height,
                    input.canvas,
                    input.zoom,
                    video,
                    cursor,
                )?;
            }
            if let Some(webcam) = &input.webcam {
                self.encode_webcam(
                    encoder,
                    view,
                    width,
                    height,
                    input.canvas,
                    input.zoom,
                    format,
                    video,
                    webcam,
                    input.camera_video.as_ref(),
                    input.camera_matte.as_ref(),
                )?;
            }
            if !input.annotations.is_empty() {
                self.encode_annotations(
                    encoder,
                    view,
                    width,
                    height,
                    input.canvas,
                    input.zoom,
                    format,
                    video,
                    input.annotations,
                )?;
            }
        }
        if let Some(subtitle) = &input.subtitle {
            self.encode_subtitle(encoder, view, width, height, format, subtitle)?;
        }
        Ok(())
    }

    /// §6.2 pass sequence onto one sRGB target of `format`. Overlays live on
    /// the card, so they need a decoded frame to be meaningful.
    pub(crate) fn compose_frame(
        &mut self,
        view: &wgpu::TextureView,
        width: u32,
        height: u32,
        input: &FrameInput,
        format: wgpu::TextureFormat,
    ) -> Result<(), RenderError> {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("lumen-render.frame.encoder"),
            });
        self.encode_compose_passes(&mut encoder, view, width, height, input, format)?;
        self.queue.submit(Some(encoder.finish()));
        Ok(())
    }

    pub(super) fn encode_background(
        &self,
        res: &FormatResources,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        width: u32,
        height: u32,
        canvas: &Canvas,
    ) -> Result<(), RenderError> {
        let stops = &canvas.background.stops;
        if stops.len() < 2 {
            return Err(RenderError::InvalidBackground(
                "gradient background needs >= 2 stops".into(),
            ));
        }
        let uniform = BgUniforms {
            stop_a: parse_stop_linear(&stops[0])?,
            stop_b: parse_stop_linear(&stops[1])?,
            geom: [
                f32::from(canvas.background.angle_deg) * std::f32::consts::PI / 180.0,
                width as f32,
                height as f32,
                0.0,
            ],
        };
        self.queue
            .write_buffer(&self.background_uniform, 0, bytemuck::bytes_of(&uniform));

        let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("lumen-render.background.pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        rpass.set_pipeline(&res.background_pipeline);
        rpass.set_bind_group(0, &res.background_bind, &[]);
        rpass.draw(0..3, 0..1);
        drop(rpass);
        Ok(())
    }

    /// §6.2 pass 2: rounded main-screen card with spring-camera NV12 sampling.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn encode_main_screen(
        &self,
        res: &FormatResources,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        width: u32,
        height: u32,
        canvas: &Canvas,
        zoom: ZoomState,
        format: wgpu::TextureFormat,
        video: &Nv12Frame,
        upload: bool,
    ) -> Result<(), RenderError> {
        let gpu = self
            .video_planes
            .as_ref()
            .expect("video textures ensured before encode");
        let bind = gpu
            .binds
            .get(&format)
            .expect("video bind group ensured for this format");
        if upload {
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &gpu.y_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                video.y,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(video.y_stride),
                    rows_per_image: Some(video.height),
                },
                wgpu::Extent3d {
                    width: video.width,
                    height: video.height,
                    depth_or_array_layers: 1,
                },
            );
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &gpu.uv_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                video.uv,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(video.uv_stride),
                    rows_per_image: Some(video.height / 2),
                },
                wgpu::Extent3d {
                    width: video.width / 2,
                    height: video.height / 2,
                    depth_or_array_layers: 1,
                },
            );
        }

        let (origin, size) = card_rect_uv(
            width,
            height,
            canvas.padding_ratio,
            video.width as f32 / video.height as f32,
        );
        let uniform = CardUniforms {
            frame: [width as f32, height as f32, canvas.corner_radius_px, 0.0],
            card: [origin[0], origin[1], size[0], size[1]],
            zoom: [zoom.center_x, zoom.center_y, zoom.scale, 0.0],
        };
        self.queue
            .write_buffer(&self.card_uniform, 0, bytemuck::bytes_of(&uniform));

        let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("lumen-render.card.pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load, // over the background pass
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        rpass.set_pipeline(&res.card_pipeline);
        rpass.set_bind_group(0, bind, &[]);
        rpass.draw(0..3, 0..1);
        drop(rpass);
        Ok(())
    }
}
