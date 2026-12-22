//! GPU offscreen export pipeline (M1-4 slice 3): composes through the
//! shared [`FrameComposer`] pass graph onto a reusable sRGB target, packs
//! directly into BT.709 limited-range NV12 via compute shader, and streams
//! results through a ring of async `MAP_READ` staging buffers — eliminating
//! per-frame allocation, sync stalls, RGBA readback clones, and CPU color
//! conversion.

use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use crate::{FrameComposer, FrameInput, RenderError};

const RING_DEPTH: usize = 3;

struct InFlightSlot<M> {
    meta: M,
    slot: usize,
    submission: wgpu::SubmissionIndex,
    rx: Receiver<Result<(), wgpu::BufferAsyncError>>,
}

/// Reusable GPU compose + BT.709 NV12 pack + ring-buffered readback pipeline.
pub struct OffscreenNv12Pipeline<M> {
    width: u32,
    height: u32,
    nv12_bytes: usize,
    target_srgb_view: wgpu::TextureView,
    nv12_gpu_buf: wgpu::Buffer,
    pack_pipeline: wgpu::ComputePipeline,
    pack_bind: wgpu::BindGroup,
    staging: Vec<wgpu::Buffer>,
    next_slot: usize,
    in_flight: VecDeque<InFlightSlot<M>>,
}

impl<M> OffscreenNv12Pipeline<M> {
    pub fn new(composer: &FrameComposer, width: u32, height: u32) -> Result<Self, RenderError> {
        if width == 0 || height == 0 || width % 4 != 0 || height % 2 != 0 {
            return Err(RenderError::InvalidVideo(format!(
                "NV12 export dimensions must be non-zero with width%4==0 and height%2==0, got {width}x{height}"
            )));
        }
        let device = composer.device();
        let nv12_bytes = (width as usize * height as usize * 3) / 2;

        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("lumen-render.nv12.target"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[wgpu::TextureFormat::Rgba8Unorm],
        });
        let target_srgb_view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let target_unorm_view = target.create_view(&wgpu::TextureViewDescriptor {
            format: Some(wgpu::TextureFormat::Rgba8Unorm),
            ..Default::default()
        });

        let params_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lumen-render.nv12.params"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM,
            mapped_at_creation: true,
        });
        {
            let params: [u32; 4] = [width, height, 0, 0];
            params_buf
                .slice(..)
                .get_mapped_range_mut()
                .copy_from_slice(bytemuck::cast_slice(&params));
        }
        params_buf.unmap();

        let nv12_gpu_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lumen-render.nv12.gpu_out"),
            size: nv12_bytes as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lumen-render.nv12.shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("nv12_pack.wgsl").into()),
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lumen-render.nv12.bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        multisampled: false,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("lumen-render.nv12.layout"),
            bind_group_layouts: &[&bgl],
            push_constant_ranges: &[],
        });
        let pack_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("lumen-render.nv12.pipeline"),
            layout: Some(&layout),
            module: &shader,
            entry_point: Some("main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            cache: None,
        });
        let pack_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("lumen-render.nv12.bind"),
            layout: &bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: params_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&target_unorm_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: nv12_gpu_buf.as_entire_binding(),
                },
            ],
        });

        let staging = (0..RING_DEPTH)
            .map(|i| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(&format!("lumen-render.nv12.staging.{i}")),
                    size: nv12_bytes as u64,
                    usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                    mapped_at_creation: false,
                })
            })
            .collect();

        Ok(Self {
            width,
            height,
            nv12_bytes,
            target_srgb_view,
            nv12_gpu_buf,
            pack_pipeline,
            pack_bind,
            staging,
            next_slot: 0,
            in_flight: VecDeque::with_capacity(RING_DEPTH),
        })
    }

    pub fn nv12_byte_len(&self) -> usize {
        self.nv12_bytes
    }

    pub fn submit(
        &mut self,
        composer: &mut FrameComposer,
        input: &FrameInput,
        meta: M,
    ) -> Result<Option<(M, Vec<u8>)>, RenderError> {
        self.submit_into(composer, input, meta, None)
    }

    /// Composes + packs + enqueues async readback for one frame. When the ring
    /// is full, drains and returns the oldest completed frame first (reusing
    /// `reuse_buf` when its length matches `nv12_byte_len()`).
    pub fn submit_into(
        &mut self,
        composer: &mut FrameComposer,
        input: &FrameInput,
        meta: M,
        reuse_buf: Option<Vec<u8>>,
    ) -> Result<Option<(M, Vec<u8>)>, RenderError> {
        let ready = if self.in_flight.len() == RING_DEPTH {
            self.drain_next_into(composer, reuse_buf)?
        } else {
            None
        };
        let slot = self.next_slot;
        self.next_slot = (self.next_slot + 1) % RING_DEPTH;

        let mut encoder =
            composer
                .device()
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("lumen-render.nv12.encoder"),
                });
        composer.encode_compose_passes(
            &mut encoder,
            &self.target_srgb_view,
            self.width,
            self.height,
            input,
            wgpu::TextureFormat::Rgba8UnormSrgb,
        )?;
        {
            let mut cpass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("lumen-render.nv12.pack"),
                timestamp_writes: None,
            });
            cpass.set_pipeline(&self.pack_pipeline);
            cpass.set_bind_group(0, &self.pack_bind, &[]);
            cpass.dispatch_workgroups(
                (self.width / 4).div_ceil(16),
                (self.height / 2).div_ceil(16),
                1,
            );
        }
        encoder.copy_buffer_to_buffer(
            &self.nv12_gpu_buf,
            0,
            &self.staging[slot],
            0,
            self.nv12_bytes as u64,
        );
        let submission = composer.queue().submit(Some(encoder.finish()));

        let (tx, rx) = channel();
        self.staging[slot]
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |res| {
                let _ = tx.send(res);
            });
        composer.device().poll(wgpu::Maintain::Poll);
        self.in_flight.push_back(InFlightSlot {
            meta,
            slot,
            submission,
            rx,
        });
        Ok(ready)
    }

    pub fn drain_next(
        &mut self,
        composer: &FrameComposer,
    ) -> Result<Option<(M, Vec<u8>)>, RenderError> {
        self.drain_next_into(composer, None)
    }

    pub fn drain_next_into(
        &mut self,
        composer: &FrameComposer,
        reuse_buf: Option<Vec<u8>>,
    ) -> Result<Option<(M, Vec<u8>)>, RenderError> {
        let Some(item) = self.in_flight.pop_front() else {
            return Ok(None);
        };
        let res = match item.rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => {
                composer
                    .device()
                    .poll(wgpu::Maintain::WaitForSubmissionIndex(item.submission));
                match item.rx.try_recv() {
                    Ok(r) => r,
                    Err(TryRecvError::Empty) => {
                        composer.device().poll(wgpu::Maintain::Wait);
                        item.rx
                            .recv()
                            .map_err(|e| RenderError::Gpu(e.to_string()))?
                    }
                    Err(e) => return Err(RenderError::Gpu(e.to_string())),
                }
            }
            Err(e) => return Err(RenderError::Gpu(e.to_string())),
        };
        res.map_err(|e| RenderError::Gpu(e.to_string()))?;

        let mapped = self.staging[item.slot].slice(..).get_mapped_range();
        let mut dst = match reuse_buf {
            Some(buf) if buf.len() == self.nv12_bytes => buf,
            _ => vec![0_u8; self.nv12_bytes],
        };
        dst.copy_from_slice(&mapped);
        drop(mapped);
        self.staging[item.slot].unmap();
        Ok(Some((item.meta, dst)))
    }
}
