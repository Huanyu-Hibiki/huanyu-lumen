// Pass 6: composited subtitle band rasterized by cosmic-text + Noto Sans CJK SC.
// Band texture is uploaded as `Rgba8UnormSrgb` (hardware linear decode), so
// multiply rgb by alpha before outputting to `PREMULTIPLIED_ALPHA_BLENDING`.

struct SubtitleUniforms {
    // xy: normalized origin uv, zw: normalized size uv
    rect: vec4<f32>,
}

@group(0) @binding(0) var<uniform> u: SubtitleUniforms;
@group(0) @binding(1) var t_sub: texture_2d<f32>;
@group(0) @binding(2) var s_sub: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    var verts = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(3.0, 1.0),
        vec2<f32>(-1.0, 1.0),
    );
    let p = verts[idx];
    var out: VsOut;
    out.pos = vec4<f32>(p, 0.0, 1.0);
    out.uv = vec2<f32>((p.x + 1.0) * 0.5, (1.0 - p.y) * 0.5);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let local = (in.uv - u.rect.xy) / u.rect.zw;
    if (local.x < 0.0 || local.x > 1.0 || local.y < 0.0 || local.y > 1.0) {
        return vec4<f32>(0.0);
    }
    let c = textureSampleLevel(t_sub, s_sub, local, 0.0);
    return vec4<f32>(c.rgb * c.a, c.a);
}
