//! §6.2 pass 6 encoding (burned-in `cosmic-text` subtitle band with active word highlight).

use std::collections::HashMap;

use super::FrameComposer;
use crate::subtitle::SubtitleRasterizer;
use crate::uniforms::SubtitleUniforms;
use crate::{RenderError, SubtitleOverlay};
use lumen_ir::SubtitleSafeArea;

pub(super) struct SubtitleGpuState {
    rasterizer: Option<SubtitleRasterizer>,
    cached_key: Option<(u32, u32, [u32; 3], SubtitleOverlay)>,
    cached_rect_uv: [f32; 4],
    tex_dims: (u32, u32),
    texture: Option<wgpu::Texture>,
    binds: HashMap<wgpu::TextureFormat, wgpu::BindGroup>,
}

impl Default for SubtitleGpuState {
    fn default() -> Self {
        Self {
            rasterizer: None,
            cached_key: None,
            cached_rect_uv: [0.0; 4],
            tex_dims: (0, 0),
            texture: None,
            binds: HashMap::new(),
        }
    }
}

impl FrameComposer {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn encode_subtitle(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        width: u32,
        height: u32,
        format: wgpu::TextureFormat,
        safe: SubtitleSafeArea,
        subtitle: &SubtitleOverlay,
    ) -> Result<(), RenderError> {
        let safe_bits = [
            safe.max_width_ratio.to_bits(),
            safe.bottom_margin_ratio.to_bits(),
            safe.center_x_uv.to_bits(),
        ];
        let needs_raster =
            self.subtitle_state
                .cached_key
                .as_ref()
                .is_none_or(|(cw, ch, csafe, cs)| {
                    *cw != width || *ch != height || *csafe != safe_bits || cs != subtitle
                });
        if needs_raster {
            let rasterizer = self
                .subtitle_state
                .rasterizer
                .get_or_insert_with(SubtitleRasterizer::new);
            let Some(band) = rasterizer.rasterize(subtitle, width, height, safe) else {
                return Ok(());
            };
            if self.subtitle_state.tex_dims != (band.width, band.height) {
                let tex = self.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("lumen-render.subtitle.tex"),
                    size: wgpu::Extent3d {
                        width: band.width,
                        height: band.height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8UnormSrgb,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                });
                self.subtitle_state.texture = Some(tex);
                self.subtitle_state.tex_dims = (band.width, band.height);
                self.subtitle_state.binds.clear();
            }
            let tex = self
                .subtitle_state
                .texture
                .as_ref()
                .expect("subtitle texture created above");
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &band.rgba,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(band.width * 4),
                    rows_per_image: Some(band.height),
                },
                wgpu::Extent3d {
                    width: band.width,
                    height: band.height,
                    depth_or_array_layers: 1,
                },
            );
            self.subtitle_state.cached_rect_uv = band.rect_uv;
            self.subtitle_state.cached_key = Some((width, height, safe_bits, subtitle.clone()));
        }

        if !self.subtitle_state.binds.contains_key(&format) {
            let tex = self
                .subtitle_state
                .texture
                .as_ref()
                .expect("subtitle texture present after raster");
            let pipeline = &self
                .pass_resources
                .get(&format)
                .expect("pass resources ensured")
                .subtitle_pipeline;
            let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("lumen-render.subtitle.bind"),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.subtitle_uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(
                            &tex.create_view(&wgpu::TextureViewDescriptor::default()),
                        ),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&self.card_sampler),
                    },
                ],
            });
            self.subtitle_state.binds.insert(format, bind);
        }

        let uniform = SubtitleUniforms {
            rect: self.subtitle_state.cached_rect_uv,
        };
        self.queue
            .write_buffer(&self.subtitle_uniform, 0, bytemuck::bytes_of(&uniform));
        let pipeline = &self
            .pass_resources
            .get(&format)
            .expect("pass resources ensured")
            .subtitle_pipeline;
        let bind = self
            .subtitle_state
            .binds
            .get(&format)
            .expect("subtitle bind ensured");

        let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("lumen-render.subtitle.pass"),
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
        Ok(())
    }
}
