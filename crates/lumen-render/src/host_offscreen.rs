use crate::{FrameComposer, FrameInput, RenderError, SurfaceHost};

/// Offscreen headless target for golden-image regression tests and the
/// export pipeline (§4 seam table row 2). No window, no OS dependency.
/// Target format is caller-selectable: goldens use `Rgba8UnormSrgb`; the
/// `Bgra8UnormSrgb` twin exists to pin byte parity with the live Windows
/// surface (预览 ≡ 导出). Readback always returns RGBA8.
pub struct OffscreenHeadlessHost {
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    frame_rgba: Option<Vec<u8>>,
}

impl OffscreenHeadlessHost {
    pub fn new(width: u32, height: u32) -> Self {
        Self::with_target_format(width, height, wgpu::TextureFormat::Rgba8UnormSrgb)
            .expect("Rgba8UnormSrgb is always supported")
    }

    /// Offscreen target in a specific sRGB format.
    pub fn with_target_format(
        width: u32,
        height: u32,
        format: wgpu::TextureFormat,
    ) -> Result<Self, RenderError> {
        match format {
            wgpu::TextureFormat::Rgba8UnormSrgb | wgpu::TextureFormat::Bgra8UnormSrgb => Ok(Self {
                width,
                height,
                format,
                frame_rgba: None,
            }),
            other => Err(RenderError::Unsupported(format!(
                "offscreen target format {other:?} not supported (sRGB RGBA/BGRA only)"
            ))),
        }
    }
}

impl SurfaceHost for OffscreenHeadlessHost {
    fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    fn resize(&mut self, width: u32, height: u32) {
        self.width = width;
        self.height = height;
    }

    fn render_frame(
        &mut self,
        composer: &mut FrameComposer,
        input: &FrameInput,
    ) -> Result<(), RenderError> {
        let (width, height) = (self.width, self.height);
        let target = composer.device().create_texture(&wgpu::TextureDescriptor {
            label: Some("lumen-render.offscreen.target"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        composer.compose_frame(&view, width, height, input, self.format)?;

        let unpadded_bpr = width * 4;
        let padded_bpr = unpadded_bpr.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
            * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let staging = composer.device().create_buffer(&wgpu::BufferDescriptor {
            label: Some("lumen-render.offscreen.readback"),
            size: (padded_bpr * height) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder =
            composer
                .device()
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("lumen-render.offscreen.readback.encoder"),
                });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_bpr),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        composer.queue().submit(Some(encoder.finish()));

        let slice = staging.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        composer.device().poll(wgpu::Maintain::Wait);
        rx.recv()
            .map_err(|e| RenderError::Gpu(e.to_string()))?
            .map_err(|e| RenderError::Gpu(e.to_string()))?;

        let mapped = slice.get_mapped_range();
        let mut rgba = Vec::with_capacity((unpadded_bpr * height) as usize);
        for row in 0..height {
            let start = (row * padded_bpr) as usize;
            rgba.extend_from_slice(&mapped[start..start + unpadded_bpr as usize]);
        }
        drop(mapped);
        staging.unmap();
        if self.format == wgpu::TextureFormat::Bgra8UnormSrgb {
            for px in rgba.chunks_exact_mut(4) {
                px.swap(0, 2); // BGRA → RGBA so readback is always RGBA8
            }
        }
        self.frame_rgba = Some(rgba);
        Ok(())
    }

    fn readback_rgba(&mut self) -> Result<Vec<u8>, RenderError> {
        self.frame_rgba
            .clone()
            .ok_or_else(|| RenderError::Unsupported("no frame composed yet".into()))
    }
}
