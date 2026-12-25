//! §6.2 pass 4 encoding (webcam PiP: placeholder, real NV12, mirror/circle,
//! and optional DirectML/fallback alpha matte cutout).

use std::collections::HashMap;

use super::FrameComposer;
use super::overlays::overlay_pass;
use super::video_planes::validate_nv12;
use crate::color::srgb_to_linear;
use crate::uniforms::{WEBCAM_PLACEHOLDER_SRGB, WebcamUniforms};
use crate::{AlphaMatteFrame, Nv12Frame, RenderError, WebcamOverlay};
use lumen_ir::{Canvas, NormRect, StageLayout, ViewportCrop, solve_webcam_corner};

#[derive(Default)]
pub(super) struct WebcamGpuState {
    video_dims: (u32, u32),
    cam_y: Option<wgpu::Texture>,
    cam_uv: Option<wgpu::Texture>,
    matte_dims: (u32, u32),
    cam_matte: Option<wgpu::Texture>,
    binds: HashMap<wgpu::TextureFormat, wgpu::BindGroup>,
}

pub(super) fn create_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("lumen-render.webcam"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../webcam.wgsl").into()),
    });
    let tex_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            multisampled: false,
            view_dimension: wgpu::TextureViewDimension::D2,
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
        },
        count: None,
    };
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("lumen-render.webcam.bgl"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            tex_entry(1),
            tex_entry(2),
            tex_entry(3),
            wgpu::BindGroupLayoutEntry {
                binding: 4,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("lumen-render.webcam.layout"),
        bind_group_layouts: &[&bgl],
        push_constant_ranges: &[],
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("lumen-render.webcam.pipeline"),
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

fn create_tex(
    device: &wgpu::Device,
    label: &'static str,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

impl FrameComposer {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn encode_webcam(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        width: u32,
        height: u32,
        canvas: &Canvas,
        stage: &StageLayout,
        vp: ViewportCrop,
        format: wgpu::TextureFormat,
        webcam: &WebcamOverlay,
        camera_video: Option<&Nv12Frame>,
        camera_matte: Option<&AlphaMatteFrame>,
    ) -> Result<(), RenderError> {
        let (target_vw, target_vh) = match camera_video {
            Some(cv) => {
                validate_nv12(cv)?;
                (cv.width, cv.height)
            }
            None => (2, 2),
        };
        if self.webcam_state.video_dims != (target_vw, target_vh)
            || self.webcam_state.cam_y.is_none()
        {
            self.webcam_state.cam_y = Some(create_tex(
                &self.device,
                "lumen-render.webcam.y",
                target_vw,
                target_vh,
                wgpu::TextureFormat::R8Unorm,
            ));
            self.webcam_state.cam_uv = Some(create_tex(
                &self.device,
                "lumen-render.webcam.uv",
                target_vw / 2,
                target_vh / 2,
                wgpu::TextureFormat::Rg8Unorm,
            ));
            self.webcam_state.video_dims = (target_vw, target_vh);
            self.webcam_state.binds.clear();
        }
        let valid_matte = camera_matte.and_then(|m| {
            let need = (m.width as usize).checked_mul(m.height as usize)?;
            if m.width > 0 && m.height > 0 && need > 0 {
                m.alpha.get(..need).map(|bytes| (m.width, m.height, bytes))
            } else {
                None
            }
        });
        let (target_mw, target_mh) = match valid_matte {
            Some((w, h, _)) => (w, h),
            None => (1, 1),
        };
        if self.webcam_state.matte_dims != (target_mw, target_mh)
            || self.webcam_state.cam_matte.is_none()
        {
            self.webcam_state.cam_matte = Some(create_tex(
                &self.device,
                "lumen-render.webcam.matte",
                target_mw,
                target_mh,
                wgpu::TextureFormat::R8Unorm,
            ));
            self.webcam_state.matte_dims = (target_mw, target_mh);
            self.webcam_state.binds.clear();
        }

        if let Some(cv) = camera_video {
            let y_tex = self.webcam_state.cam_y.as_ref().expect("cam_y ensured");
            let uv_tex = self.webcam_state.cam_uv.as_ref().expect("cam_uv ensured");
            self.queue.write_texture(
                y_tex.as_image_copy(),
                cv.y,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(cv.y_stride),
                    rows_per_image: Some(cv.height),
                },
                wgpu::Extent3d {
                    width: cv.width,
                    height: cv.height,
                    depth_or_array_layers: 1,
                },
            );
            self.queue.write_texture(
                uv_tex.as_image_copy(),
                cv.uv,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(cv.uv_stride),
                    rows_per_image: Some(cv.height / 2),
                },
                wgpu::Extent3d {
                    width: cv.width / 2,
                    height: cv.height / 2,
                    depth_or_array_layers: 1,
                },
            );
        }
        let has_matte = if let Some((mw, mh, bytes)) = valid_matte {
            let m_tex = self
                .webcam_state
                .cam_matte
                .as_ref()
                .expect("cam_matte ensured");
            self.queue.write_texture(
                m_tex.as_image_copy(),
                bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(mw),
                    rows_per_image: Some(mh),
                },
                wgpu::Extent3d {
                    width: mw,
                    height: mh,
                    depth_or_array_layers: 1,
                },
            );
            true
        } else {
            false
        };

        if !self.webcam_state.binds.contains_key(&format) {
            let pipeline = &self
                .pass_resources
                .get(&format)
                .expect("pass resources ensured")
                .webcam_pipeline;
            let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("lumen-render.webcam.bind"),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.webcam_uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(
                            &self
                                .webcam_state
                                .cam_y
                                .as_ref()
                                .expect("cam_y")
                                .create_view(&wgpu::TextureViewDescriptor::default()),
                        ),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(
                            &self
                                .webcam_state
                                .cam_uv
                                .as_ref()
                                .expect("cam_uv")
                                .create_view(&wgpu::TextureViewDescriptor::default()),
                        ),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(
                            &self
                                .webcam_state
                                .cam_matte
                                .as_ref()
                                .expect("cam_matte")
                                .create_view(&wgpu::TextureViewDescriptor::default()),
                        ),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::Sampler(&self.card_sampler),
                    },
                ],
            });
            self.webcam_state.binds.insert(format, bind);
        }

        let focus = if vp.scale_x <= 1.0 + 1e-4 && vp.scale_y <= 1.0 + 1e-4 {
            NormRect {
                x: 0.0,
                y: 0.0,
                w: 0.0,
                h: 0.0,
            }
        } else {
            let sx = vp.scale_x.max(1e-6);
            let sy = vp.scale_y.max(1e-6);
            NormRect {
                x: vp.center_x - 0.5 / sx,
                y: vp.center_y - 0.5 / sy,
                w: 1.0 / sx,
                h: 1.0 / sy,
            }
        };
        let is_fullscreen = webcam.layout.size >= 0.999 && webcam.layout.margin <= 0.001;
        let (pip_uv, corner_radius, circular, uv_scale) =
            if let Some(rect) = stage.split_webcam_rect_uv {
                let scale = match camera_video {
                    Some(cv) => {
                        let pane_w = (rect[2] * width as f32).max(1.0);
                        let pane_h = (rect[3] * height as f32).max(1.0);
                        let pane_aspect = pane_w / pane_h;
                        let cam_aspect = (cv.width as f32 / cv.height.max(1) as f32).max(1e-4);
                        if cam_aspect >= pane_aspect {
                            (pane_aspect / cam_aspect, 1.0)
                        } else {
                            (1.0, cam_aspect / pane_aspect)
                        }
                    }
                    None => (1.0, 1.0),
                };
                (rect, 0.0, false, scale)
            } else if is_fullscreen {
                ([0.0, 0.0, 1.0, 1.0], 0.0, webcam.circular, (1.0, 1.0))
            } else {
                let corner =
                    solve_webcam_corner(focus, &webcam.layout, webcam.preferred, webcam.dwell_us);
                let rect = webcam.layout.corner_rect(corner);
                let origin = stage.card_origin_uv;
                let size = stage.card_size_uv;
                (
                    [
                        origin[0] + rect.x * size[0],
                        origin[1] + rect.y * size[1],
                        rect.w * size[0],
                        rect.h * size[1],
                    ],
                    canvas.corner_radius_px,
                    webcam.circular,
                    (1.0, 1.0),
                )
            };
        let uniform = WebcamUniforms {
            frame: [width as f32, height as f32, corner_radius, uv_scale.0],
            pip: pip_uv,
            fill: [
                srgb_to_linear(f32::from(WEBCAM_PLACEHOLDER_SRGB[0]) / 255.0),
                srgb_to_linear(f32::from(WEBCAM_PLACEHOLDER_SRGB[1]) / 255.0),
                srgb_to_linear(f32::from(WEBCAM_PLACEHOLDER_SRGB[2]) / 255.0),
                if camera_video.is_some() { 1.0 } else { 0.0 },
            ],
            flags: [
                if webcam.mirror { 1.0 } else { 0.0 },
                if circular { 1.0 } else { 0.0 },
                if has_matte { 1.0 } else { 0.0 },
                uv_scale.1,
            ],
        };
        self.queue
            .write_buffer(&self.webcam_uniform, 0, bytemuck::bytes_of(&uniform));
        let pipeline = &self
            .pass_resources
            .get(&format)
            .expect("pass resources ensured")
            .webcam_pipeline;
        let bind = self
            .webcam_state
            .binds
            .get(&format)
            .expect("webcam bind ensured");
        overlay_pass(encoder, view, "lumen-render.webcam.pass", pipeline, bind);
        Ok(())
    }
}
