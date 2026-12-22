//! Owns the GPU context and the single WGSL shader graph (§6.2 pass sequence:
//! background → main-screen card → cursor → webcam PiP). Shared identically
//! by every [`crate::SurfaceHost`] so that 预览 ≡ 导出 (§6.2).

mod overlays;
mod passes;

use crate::uniforms::{BgUniforms, CardUniforms, OverlayUniforms};
use crate::{FrameInput, RenderError};
use passes::VideoPlanes;

pub struct FrameComposer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    background_pipeline: wgpu::RenderPipeline,
    background_uniform: wgpu::Buffer,
    background_bind: wgpu::BindGroup,
    card_pipeline: wgpu::RenderPipeline,
    card_uniform: wgpu::Buffer,
    card_sampler: wgpu::Sampler,
    video_planes: Option<VideoPlanes>,
    cursor_pipeline: wgpu::RenderPipeline,
    cursor_uniform: wgpu::Buffer,
    cursor_bind: wgpu::BindGroup,
    webcam_pipeline: wgpu::RenderPipeline,
    webcam_uniform: wgpu::Buffer,
    webcam_bind: wgpu::BindGroup,
}

impl FrameComposer {
    /// Creates the compositor on the default hardware (or fallback) GPU.
    pub fn new_headless() -> Result<Self, RenderError> {
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
        .ok_or(RenderError::NoGpuAdapter)?;
        Self::new_on_adapter(&adapter)
    }

    fn new_on_adapter(adapter: &wgpu::Adapter) -> Result<Self, RenderError> {
        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("lumen-render.device"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::downlevel_defaults(),
                memory_hints: wgpu::MemoryHints::Performance,
            },
            None,
        ))
        .map_err(|e| RenderError::DeviceRequest(e.to_string()))?;

        let uniform_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let uniform_buffer = |label, size| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };

        let bg_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lumen-render.background"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../bg.wgsl").into()),
        });
        let card_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lumen-render.card"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../card.wgsl").into()),
        });
        let cursor_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lumen-render.cursor"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../cursor.wgsl").into()),
        });
        let webcam_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lumen-render.webcam"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../webcam.wgsl").into()),
        });

        let bg_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lumen-render.background.bgl"),
            entries: &[uniform_entry(0)],
        });
        let card_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lumen-render.card.bgl"),
            entries: &[
                uniform_entry(0),
                texture_entry(1),
                texture_entry(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let overlay_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lumen-render.overlay.bgl"),
            entries: &[uniform_entry(0)],
        });

        let background_uniform = uniform_buffer(
            "lumen-render.background.uniforms",
            std::mem::size_of::<BgUniforms>() as u64,
        );
        let card_uniform = uniform_buffer(
            "lumen-render.card.uniforms",
            std::mem::size_of::<CardUniforms>() as u64,
        );
        let cursor_uniform = uniform_buffer(
            "lumen-render.cursor.uniforms",
            std::mem::size_of::<OverlayUniforms>() as u64,
        );
        let webcam_uniform = uniform_buffer(
            "lumen-render.webcam.uniforms",
            std::mem::size_of::<OverlayUniforms>() as u64,
        );

        let background_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("lumen-render.background.bind"),
            layout: &bg_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: background_uniform.as_entire_binding(),
            }],
        });
        let card_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("lumen-render.card.sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        // Slices 1–2 target offscreen Rgba8UnormSrgb only; the live surface
        // host (slice 3) adds its preferred swapchain format per red test.
        let premultiplied = wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING;
        let background_pipeline = Self::pipeline(
            &device,
            &bg_shader,
            "vs_main",
            "fs_main",
            &pipeline_layout(&device, &[&bg_bgl]),
            wgpu::BlendState::REPLACE,
        );
        let card_pipeline = Self::pipeline(
            &device,
            &card_shader,
            "vs_main",
            "fs_main",
            &pipeline_layout(&device, &[&card_bgl]),
            premultiplied,
        );
        let cursor_pipeline = Self::pipeline(
            &device,
            &cursor_shader,
            "vs_main",
            "fs_main",
            &pipeline_layout(&device, &[&overlay_bgl]),
            premultiplied,
        );
        let webcam_pipeline = Self::pipeline(
            &device,
            &webcam_shader,
            "vs_main",
            "fs_main",
            &pipeline_layout(&device, &[&overlay_bgl]),
            premultiplied,
        );
        let cursor_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("lumen-render.cursor.bind"),
            layout: &cursor_pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: cursor_uniform.as_entire_binding(),
            }],
        });
        let webcam_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("lumen-render.webcam.bind"),
            layout: &webcam_pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: webcam_uniform.as_entire_binding(),
            }],
        });

        Ok(Self {
            device,
            queue,
            background_pipeline,
            background_uniform,
            background_bind,
            card_pipeline,
            card_uniform,
            card_sampler,
            video_planes: None,
            cursor_pipeline,
            cursor_uniform,
            cursor_bind,
            webcam_pipeline,
            webcam_uniform,
            webcam_bind,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn pipeline(
        device: &wgpu::Device,
        shader: &wgpu::ShaderModule,
        vs: &'static str,
        fs: &'static str,
        layout: &wgpu::PipelineLayout,
        blend: wgpu::BlendState,
    ) -> wgpu::RenderPipeline {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("lumen-render.pipeline"),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some(vs),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some(fs),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8UnormSrgb,
                    blend: Some(blend),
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

    pub(crate) fn device(&self) -> &wgpu::Device {
        &self.device
    }

    pub(crate) fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    /// §6.2 pass sequence onto one sRGB target. Overlays live on the card, so
    /// they need a decoded frame to be meaningful.
    pub(crate) fn compose_frame(
        &mut self,
        view: &wgpu::TextureView,
        width: u32,
        height: u32,
        input: &FrameInput,
    ) -> Result<(), RenderError> {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("lumen-render.frame.encoder"),
            });
        self.encode_background(&mut encoder, view, width, height, input.canvas)?;
        if let Some(video) = &input.video {
            self.encode_main_screen(
                &mut encoder,
                view,
                width,
                height,
                input.canvas,
                input.zoom,
                video,
            )?;
            if let Some(cursor) = &input.cursor {
                if cursor.style.visible {
                    self.encode_cursor(
                        &mut encoder,
                        view,
                        width,
                        height,
                        input.canvas,
                        input.zoom,
                        video,
                        cursor,
                    )?;
                }
            }
            if let Some(webcam) = &input.webcam {
                self.encode_webcam(
                    &mut encoder,
                    view,
                    width,
                    height,
                    input.canvas,
                    input.zoom,
                    video,
                    webcam,
                )?;
            }
        }
        self.queue.submit(Some(encoder.finish()));
        Ok(())
    }
}

fn texture_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            multisampled: false,
            view_dimension: wgpu::TextureViewDimension::D2,
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
        },
        count: None,
    }
}

fn pipeline_layout(device: &wgpu::Device, bgls: &[&wgpu::BindGroupLayout]) -> wgpu::PipelineLayout {
    device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("lumen-render.layout"),
        bind_group_layouts: bgls,
        push_constant_ranges: &[],
    })
}
