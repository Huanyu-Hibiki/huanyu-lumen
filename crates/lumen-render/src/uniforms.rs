//! Uniform block layouts for the §6.2 pass sequence (packed as `vec4` rows to
//! satisfy WGSL uniform alignment).

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct BgUniforms {
    pub(crate) stop_a: [f32; 4],
    pub(crate) stop_b: [f32; 4],
    // x: angle radians, y: target width, z: target height
    pub(crate) geom: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct CardUniforms {
    // xy: target size px, z: corner radius px
    pub(crate) frame: [f32; 4],
    // xy: card origin uv, zw: card size uv
    pub(crate) card: [f32; 4],
    // xy: spring camera centre, z: scale
    pub(crate) zoom: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct OverlayUniforms {
    // xy: target size px, z: corner radius px, w: ripple progress (<0 none)
    pub(crate) frame: [f32; 4],
    // cursor: xy position px, z size_scale | webcam: xy origin uv, zw size uv
    pub(crate) rect: [f32; 4],
    // cursor: card origin/size uv | webcam: placeholder colour linear rgb
    pub(crate) aux: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct SubtitleUniforms {
    // xy: band origin uv, zw: band size uv
    pub(crate) rect: [f32; 4],
}

pub(crate) const MAX_ANNOTATIONS: usize = 32;
pub(crate) const ANNOTATION_STRIDE: u64 = 256;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct AnnotationUniforms {
    // xy: target px, z: card corner radius px, w: kind (0=blur,1=mosaic,2=highlight,3=arrow)
    pub(crate) frame: [f32; 4],
    // xy: card origin uv, zw: card size uv
    pub(crate) card: [f32; 4],
    // xy: zoom centre, z: scale, w: strength
    pub(crate) zoom: [f32; 4],
    // blur/mosaic/highlight: [x,y,w,h] | arrow: [x0,y0,x1,y1] in source UV
    pub(crate) rect: [f32; 4],
    // rgb in linear light, a unused
    pub(crate) color: [f32; 4],
}

/// Renderer design constant until real camera frames arrive (M1-2/M3):
/// `#26303F` in sRGB bytes, decoded to linear light at encode time.
pub(crate) const WEBCAM_PLACEHOLDER_SRGB: [u8; 3] = [38, 48, 63];
