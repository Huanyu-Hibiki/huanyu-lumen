use crate::RenderError;
use lumen_ir::Canvas;

/// Owns the GPU context and the single WGSL shader graph (§6.2 pass sequence).
/// Pass 1 (canvas background) landed in slice 1; passes 2–4 arrive per red
/// test in the next slice. Shared identically by every [`crate::SurfaceHost`]
/// so that 预览 ≡ 导出 (§6.2).
pub struct FrameComposer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    background_pipeline: wgpu::RenderPipeline,
    background_uniform: wgpu::Buffer,
    background_bind: wgpu::BindGroup,
}

/// sRGB-encoded CSS hex stop (`#rrggbb`) decoded to linear RGBA.
fn parse_stop_linear(hex: &str) -> Result<[f32; 4], RenderError> {
    let digits = hex
        .strip_prefix('#')
        .ok_or_else(|| RenderError::InvalidBackground(format!("stop {hex:?} must be #rrggbb")))?;
    if digits.len() != 6 {
        return Err(RenderError::InvalidBackground(format!(
            "stop {hex:?} must be #rrggbb"
        )));
    }
    let channel = |i: usize| -> Result<f32, RenderError> {
        let raw = u8::from_str_radix(&digits[i..i + 2], 16)
            .map_err(|_| RenderError::InvalidBackground(format!("stop {hex:?} is not hex")))?;
        Ok(srgb_to_linear(raw as f32 / 255.0))
    };
    Ok([channel(0)?, channel(2)?, channel(4)?, 1.0])
}

/// IEC 61966-2-1 transfer function, colour → linear light.
fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct BgUniforms {
    stop_a: [f32; 4],
    stop_b: [f32; 4],
    // x: angle radians, y: target width, z: target height
    geom: [f32; 4],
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

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lumen-render.composer"),
            source: wgpu::ShaderSource::Wgsl(include_str!("bg.wgsl").into()),
        });

        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lumen-render.background.bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let background_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lumen-render.background.uniforms"),
            size: std::mem::size_of::<BgUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let background_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("lumen-render.background.bind"),
            layout: &bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: background_uniform.as_entire_binding(),
            }],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("lumen-render.background.pl"),
            bind_group_layouts: &[&bgl],
            push_constant_ranges: &[],
        });

        // Slice 1 targets offscreen Rgba8UnormSrgb only; the live surface host
        // (slice 3) adds its preferred swapchain format per red test.
        let background_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("lumen-render.background.pipeline"),
            layout: Some(&pipeline_layout),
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
                    format: wgpu::TextureFormat::Rgba8UnormSrgb,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        Ok(Self {
            device,
            queue,
            background_pipeline,
            background_uniform,
            background_bind,
        })
    }

    pub(crate) fn device(&self) -> &wgpu::Device {
        &self.device
    }

    pub(crate) fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    /// §6.2 pass 1: stage background covering the full target. `view` must be
    /// `Rgba8UnormSrgb` (sRGB encode happens in the fixed-function stage).
    pub(crate) fn compose_background(
        &self,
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

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("lumen-render.background.encoder"),
            });
        {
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
            rpass.set_pipeline(&self.background_pipeline);
            rpass.set_bind_group(0, &self.background_bind, &[]);
            rpass.draw(0..3, 0..1);
        }
        self.queue.submit(Some(encoder.finish()));
        Ok(())
    }
}
