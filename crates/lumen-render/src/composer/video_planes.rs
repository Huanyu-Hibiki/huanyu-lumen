//! NV12 video plane texture cache (CPU upload + zero-copy DX12 import)
//! split from `passes.rs` to keep every source file under 400 lines.

use std::collections::HashMap;

use super::FrameComposer;
use crate::{Nv12Frame, RenderError};

/// GPU mirror of one NV12 frame size; textures recreated only when dimensions
/// change or switching between owned upload textures and zero-copy import.
pub(super) struct VideoPlanes {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) zero_copy: bool,
    pub(super) y_tex: wgpu::Texture,
    pub(super) uv_tex: wgpu::Texture,
    pub(super) binds: HashMap<wgpu::TextureFormat, wgpu::BindGroup>,
}

impl VideoPlanes {
    pub(super) fn from_zero_copy(
        width: u32,
        height: u32,
        y_tex: wgpu::Texture,
        uv_tex: wgpu::Texture,
    ) -> Self {
        Self {
            width,
            height,
            zero_copy: true,
            y_tex,
            uv_tex,
            binds: HashMap::new(),
        }
    }
}

/// NV12 payload sanity: non-zero even dims, valid strides, planes large enough.
pub(super) fn validate_nv12(video: &Nv12Frame) -> Result<(), RenderError> {
    if video.width == 0 || video.height == 0 || video.width % 2 != 0 || video.height % 2 != 0 {
        return Err(RenderError::InvalidVideo(
            "NV12 dimensions must be non-zero and even".into(),
        ));
    }
    if video.y_stride < video.width {
        return Err(RenderError::InvalidVideo(
            "luma stride smaller than frame width".into(),
        ));
    }
    if video.uv_stride < video.width {
        return Err(RenderError::InvalidVideo(
            "chroma stride smaller than frame width".into(),
        ));
    }
    let y_need = usize::try_from(video.y_stride)
        .ok()
        .and_then(|s| s.checked_mul(video.height as usize))
        .ok_or_else(|| RenderError::InvalidVideo("luma buffer size overflow".into()))?;
    if video.y.len() < y_need {
        return Err(RenderError::InvalidVideo(
            "luma plane smaller than stride × height".into(),
        ));
    }
    let uv_need = usize::try_from(video.uv_stride)
        .ok()
        .and_then(|s| s.checked_mul((video.height / 2) as usize))
        .ok_or_else(|| RenderError::InvalidVideo("chroma buffer size overflow".into()))?;
    if video.uv.len() < uv_need {
        return Err(RenderError::InvalidVideo(
            "chroma plane smaller than stride × height/2".into(),
        ));
    }
    Ok(())
}

impl FrameComposer {
    pub(super) fn ensure_video_textures(
        &mut self,
        width: u32,
        height: u32,
        format: wgpu::TextureFormat,
    ) {
        let size_matches = self
            .video_planes
            .as_ref()
            .is_some_and(|p| !p.zero_copy && p.width == width && p.height == height);
        if !size_matches {
            let y_tex = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("lumen-render.video.y"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let uv_tex = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("lumen-render.video.uv"),
                size: wgpu::Extent3d {
                    width: width / 2,
                    height: height / 2,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rg8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            self.video_planes = Some(VideoPlanes {
                width,
                height,
                zero_copy: false,
                y_tex,
                uv_tex,
                binds: HashMap::new(),
            });
            self.annotation_state.binds.clear();
        }
        self.ensure_video_bind(format);
    }

    pub(super) fn ensure_video_bind(&mut self, format: wgpu::TextureFormat) {
        let needs_bind = self
            .video_planes
            .as_ref()
            .is_some_and(|p| !p.binds.contains_key(&format));
        if needs_bind {
            let bind = {
                let card_pipeline = &self
                    .pass_resources
                    .get(&format)
                    .expect("pass resources ensured before video textures")
                    .card_pipeline;
                let gpu = self.video_planes.as_ref().expect("ensured above");
                self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("lumen-render.video.bind"),
                    layout: &card_pipeline.get_bind_group_layout(0),
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: self.card_uniform.as_entire_binding(),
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
                })
            };
            if let Some(gpu) = self.video_planes.as_mut() {
                gpu.binds.insert(format, bind);
            }
        }
    }
}
