struct CardUniforms {
    frame: vec4<f32>, // xy: target size px, z: corner radius px, w: unused
    card: vec4<f32>,  // xy: card origin uv, zw: card size uv
    zoom: vec4<f32>,  // xy: viewport crop centre (source uv), zw: scale_x, scale_y
};

@group(0) @binding(0) var<uniform> u: CardUniforms;
@group(0) @binding(1) var y_tex: texture_2d<f32>;
@group(0) @binding(2) var uv_tex: texture_2d<f32>;
@group(0) @binding(3) var lin_smp: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VsOut {
    var xy = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    var out: VsOut;
    out.pos = vec4<f32>(xy[vi], 0.0, 1.0);
    return out;
}

fn srgb_to_linear(c: f32) -> f32 {
    return select(pow((c + 0.055) / 1.055, 2.4), c / 12.92, c <= 0.04045);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let uv = in.pos.xy / u.frame.xy;

    // Rounded-rect SDF in pixels (positive outside); 1 px analytic AA band.
    let origin_px = u.card.xy * u.frame.xy;
    let size_px = u.card.zw * u.frame.xy;
    let centre_px = origin_px + size_px * 0.5;
    let half_inner = (size_px - vec2<f32>(2.0 * u.frame.z)) * 0.5;
    let q = abs(in.pos.xy - centre_px) - half_inner;
    let d = length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - u.frame.z;
    let alpha = saturate(0.5 - d);
    if (alpha <= 0.0) {
        return vec4<f32>(0.0); // premultiplied zero keeps the background pass
    }

    // Spring camera: card UV -> source UV (clamp guards roundoff at edges).
    let uv_card = (uv - u.card.xy) / u.card.zw;
    let uv_src = clamp(
        u.zoom.xy + (uv_card - vec2<f32>(0.5, 0.5)) / max(u.zoom.zw, vec2<f32>(1e-4)),
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 1.0),
    );

    // NV12: luma + interleaved chroma (hardware bilinear also upsamples UV).
    let y_raw = textureSampleLevel(y_tex, lin_smp, uv_src, 0.0).r;
    let cbr = textureSampleLevel(uv_tex, lin_smp, uv_src, 0.0).rg;

    // BT.709 limited-range YCbCr (Y 16..235, Cb/Cr 16..240) -> R'G'B',
    // matching `lumen-media::color` and `nv12_pack.wgsl` (no double crush).
    let y = (y_raw - 16.0 / 255.0) * (255.0 / 219.0);
    let cb = (cbr.x - 128.0 / 255.0) * (255.0 / 224.0);
    let cr = (cbr.y - 128.0 / 255.0) * (255.0 / 224.0);
    var rgb = vec3<f32>(
        y + 1.5748 * cr,
        y - 0.1873 * cb - 0.4681 * cr,
        y + 1.8556 * cb,
    );
    rgb = clamp(rgb, vec3<f32>(0.0, 0.0, 0.0), vec3<f32>(1.0, 1.0, 1.0));

    // Composite in linear light; the sRGB target re-encodes (预览 ≡ 导出).
    let lin = vec3<f32>(
        srgb_to_linear(rgb.r),
        srgb_to_linear(rgb.g),
        srgb_to_linear(rgb.b),
    );
    return vec4<f32>(lin * alpha, alpha);
}
