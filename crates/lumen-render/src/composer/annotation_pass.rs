//! §6.2 pass 5 encoding (Tier 2 blur / mosaic / highlight / arrow annotations).

use std::collections::HashMap;

use super::FrameComposer;
use crate::color::parse_stop_linear;
use crate::uniforms::{ANNOTATION_STRIDE, AnnotationUniforms, MAX_ANNOTATIONS};
use crate::{AnnotationKind, AnnotationOverlay, Nv12Frame, RenderError};
use lumen_ir::{Canvas, StageLayout, ViewportCrop};

#[derive(Default)]
pub(super) struct AnnotationGpuState {
    video_dims: (u32, u32),
    pub(super) binds: HashMap<wgpu::TextureFormat, wgpu::BindGroup>,
}

pub(super) fn create_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("lumen-render.annotation"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../annotation.wgsl").into()),
    });
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("lumen-render.annotation.bgl"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: std::num::NonZeroU64::new(std::mem::size_of::<
                        AnnotationUniforms,
                    >() as u64),
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    multisampled: false,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    multisampled: false,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("lumen-render.annotation.layout"),
        bind_group_layouts: &[&bgl],
        push_constant_ranges: &[],
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("lumen-render.annotation.pipeline"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview: None,
        cache: None,
    })
}

fn kind_id(kind: AnnotationKind) -> f32 {
    match kind {
        AnnotationKind::Blur => 0.0,
        AnnotationKind::Mosaic => 1.0,
        AnnotationKind::Highlight => 2.0,
        AnnotationKind::Arrow => 3.0,
    }
}

impl FrameComposer {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn encode_annotations(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        width: u32,
        height: u32,
        canvas: &Canvas,
        stage: &StageLayout,
        vp: ViewportCrop,
        format: wgpu::TextureFormat,
        video: &Nv12Frame,
        annotations: &[AnnotationOverlay],
    ) -> Result<(), RenderError> {
        let count = annotations.len().min(MAX_ANNOTATIONS);
        if count == 0 {
            return Ok(());
        }
        let dims = (video.width, video.height);
        if self.annotation_state.video_dims != dims {
            self.annotation_state.binds.clear();
            self.annotation_state.video_dims = dims;
        }
        if !self.annotation_state.binds.contains_key(&format) {
            let gpu = self
                .video_planes
                .as_ref()
                .expect("video textures ensured before annotation pass");
            let pipeline = &self
                .pass_resources
                .get(&format)
                .expect("pass resources ensured")
                .annotation_pipeline;
            let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("lumen-render.annotation.bind"),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &self.annotation_uniform,
                            offset: 0,
                            size: std::num::NonZeroU64::new(
                                std::mem::size_of::<AnnotationUniforms>() as u64,
                            ),
                        }),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(
                            &gpu.y_tex
                                .create_view(&wgpu::TextureViewDescriptor::default()),
                        ),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(
                            &gpu.uv_tex
                                .create_view(&wgpu::TextureViewDescriptor::default()),
                        ),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::Sampler(&self.card_sampler),
                    },
                ],
            });
            self.annotation_state.binds.insert(format, bind);
        }

        let origin = stage.card_origin_uv;
        let size = stage.card_size_uv;
        let corner_radius = if stage.split_webcam_rect_uv.is_some() {
            0.0
        } else {
            canvas.corner_radius_px
        };
        for (i, ann) in annotations.iter().take(count).enumerate() {
            let color = parse_stop_linear(&ann.color).unwrap_or([0.92, 0.35, 0.01, 1.0]);
            let uniform = AnnotationUniforms {
                frame: [
                    width as f32,
                    height as f32,
                    corner_radius,
                    kind_id(ann.kind),
                ],
                card: [origin[0], origin[1], size[0], size[1]],
                zoom: [vp.center_x, vp.center_y, vp.scale_x, vp.scale_y],
                rect: ann.rect,
                color: [color[0], color[1], color[2], ann.strength.clamp(0.05, 1.0)],
                video: [video.width as f32, video.height as f32, 0.0, 0.0],
            };
            self.queue.write_buffer(
                &self.annotation_uniform,
                i as u64 * ANNOTATION_STRIDE,
                bytemuck::bytes_of(&uniform),
            );
        }

        let pipeline = &self
            .pass_resources
            .get(&format)
            .expect("pass resources ensured")
            .annotation_pipeline;
        let bind = self
            .annotation_state
            .binds
            .get(&format)
            .expect("annotation bind ensured");
        let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("lumen-render.annotation.pass"),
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
        for i in 0..count {
            rpass.set_bind_group(0, bind, &[(i as u32) * ANNOTATION_STRIDE as u32]);
            rpass.draw(0..3, 0..1);
        }
        drop(rpass);
        Ok(())
    }
}
