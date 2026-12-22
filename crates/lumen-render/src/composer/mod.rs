//! Owns the GPU context and the single WGSL shader graph (§6.2 pass sequence:
//! background → main-screen card → cursor → webcam PiP). Shared identically
//! by every [`crate::SurfaceHost`] so that 预览 ≡ 导出 (§6.2). Pass pipelines
//! are built per target format: offscreen export/goldens use
//! `Rgba8UnormSrgb`, the live Windows surface reports `Bgra8UnormSrgb`, and
//! both must compose identical colours.

mod overlays;
mod passes;

use crate::uniforms::{BgUniforms, CardUniforms, OverlayUniforms};
use crate::{FrameInput, RenderError};
use passes::VideoPlanes;
use std::collections::HashMap;

pub struct FrameComposer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    background_uniform: wgpu::Buffer,
    card_uniform: wgpu::Buffer,
    card_sampler: wgpu::Sampler,
    video_planes: Option<VideoPlanes>,
    cursor_uniform: wgpu::Buffer,
    webcam_uniform: wgpu::Buffer,
    pass_resources: HashMap<wgpu::TextureFormat, FormatResources>,
}

/// One format's pass pipelines + the bind groups bound to their layouts.
/// wgpu considers layouts from different pipelines distinct, so every
/// target format owns its own set.
pub(super) struct FormatResources {
    background_pipeline: wgpu::RenderPipeline,
    background_bind: wgpu::BindGroup,
    card_pipeline: wgpu::RenderPipeline,
    cursor_pipeline: wgpu::RenderPipeline,
    cursor_bind: wgpu::BindGroup,
    webcam_pipeline: wgpu::RenderPipeline,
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

    /// Builds the compositor on an arbitrary adapter (used by live surface
    /// hosts, which pick the adapter that can present their surface).
    pub(crate) fn new_on_adapter(adapter: &wgpu::Adapter) -> Result<Self, RenderError> {
        // Slice ⑤ measured gate: the screen-max preview slot reaches 2204×1240,
        // above `Limits::downlevel_defaults()`'s 2048 texture dimension — the
        // swapchain configure then fails validation. Product platforms
        // (D3D12 / Metal) support 8192+, so request the default limits.
        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("lumen-render.device"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default(),
                memory_hints: wgpu::MemoryHints::Performance,
            },
            None,
        ))
        .map_err(|e| RenderError::DeviceRequest(e.to_string()))?;

        let uniform_buffer = |label: &str, size: u64| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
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
        let card_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("lumen-render.card.sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        Ok(Self {
            device,
            queue,
            background_uniform,
            card_uniform,
            card_sampler,
            video_planes: None,
            cursor_uniform,
            webcam_uniform,
            pass_resources: HashMap::new(),
        })
    }

    /// Lazily builds (once per target format) the pass pipelines and their
    /// bind groups. Bind groups reference the composer-owned uniform buffers.
    fn ensure_pipelines(&mut self, format: wgpu::TextureFormat) {
        if self.pass_resources.contains_key(&format) {
            return;
        }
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
        let texture_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                multisampled: false,
                view_dimension: wgpu::TextureViewDimension::D2,
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
            },
            count: None,
        };

        let bg_shader = self
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("lumen-render.background"),
                source: wgpu::ShaderSource::Wgsl(include_str!("../bg.wgsl").into()),
            });
        let card_shader = self
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("lumen-render.card"),
                source: wgpu::ShaderSource::Wgsl(include_str!("../card.wgsl").into()),
            });
        let cursor_shader = self
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("lumen-render.cursor"),
                source: wgpu::ShaderSource::Wgsl(include_str!("../cursor.wgsl").into()),
            });
        let webcam_shader = self
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("lumen-render.webcam"),
                source: wgpu::ShaderSource::Wgsl(include_str!("../webcam.wgsl").into()),
            });

        let bg_bgl = self
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("lumen-render.background.bgl"),
                entries: &[uniform_entry(0)],
            });
        let card_bgl = self
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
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
        let overlay_bgl = self
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("lumen-render.overlay.bgl"),
                entries: &[uniform_entry(0)],
            });

        let premultiplied = wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING;
        let background_pipeline = Self::pipeline(
            &self.device,
            &bg_shader,
            "vs_main",
            "fs_main",
            &pipeline_layout(&self.device, &[&bg_bgl]),
            wgpu::BlendState::REPLACE,
            format,
        );
        let card_pipeline = Self::pipeline(
            &self.device,
            &card_shader,
            "vs_main",
            "fs_main",
            &pipeline_layout(&self.device, &[&card_bgl]),
            premultiplied,
            format,
        );
        let cursor_pipeline = Self::pipeline(
            &self.device,
            &cursor_shader,
            "vs_main",
            "fs_main",
            &pipeline_layout(&self.device, &[&overlay_bgl]),
            premultiplied,
            format,
        );
        let webcam_pipeline = Self::pipeline(
            &self.device,
            &webcam_shader,
            "vs_main",
            "fs_main",
            &pipeline_layout(&self.device, &[&overlay_bgl]),
            premultiplied,
            format,
        );

        let background_bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("lumen-render.background.bind"),
            layout: &background_pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: self.background_uniform.as_entire_binding(),
            }],
        });
        let cursor_bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("lumen-render.cursor.bind"),
            layout: &cursor_pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: self.cursor_uniform.as_entire_binding(),
            }],
        });
        let webcam_bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("lumen-render.webcam.bind"),
            layout: &webcam_pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: self.webcam_uniform.as_entire_binding(),
            }],
        });

        self.pass_resources.insert(
            format,
            FormatResources {
                background_pipeline,
                background_bind,
                card_pipeline,
                cursor_pipeline,
                cursor_bind,
                webcam_pipeline,
                webcam_bind,
            },
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn pipeline(
        device: &wgpu::Device,
        shader: &wgpu::ShaderModule,
        vs: &'static str,
        fs: &'static str,
        layout: &wgpu::PipelineLayout,
        blend: wgpu::BlendState,
        format: wgpu::TextureFormat,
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
                    format,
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
        self.ensure_pipelines(format);
        if let Some(video) = &input.video {
            passes::validate_nv12(video)?;
            self.ensure_video_textures(video.width, video.height, format);
        }
        let res = self
            .pass_resources
            .get(&format)
            .expect("pass resources ensured above");

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("lumen-render.frame.encoder"),
            });
        self.encode_background(res, &mut encoder, view, width, height, input.canvas)?;
        if let Some(video) = &input.video {
            self.encode_main_screen(
                res,
                &mut encoder,
                view,
                width,
                height,
                input.canvas,
                input.zoom,
                format,
                video,
            )?;
            if let Some(cursor) = &input.cursor {
                if cursor.style.visible {
                    self.encode_cursor(
                        res,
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
                    res,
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

fn pipeline_layout(device: &wgpu::Device, bgls: &[&wgpu::BindGroupLayout]) -> wgpu::PipelineLayout {
    device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("lumen-render.layout"),
        bind_group_layouts: bgls,
        push_constant_ranges: &[],
    })
}
