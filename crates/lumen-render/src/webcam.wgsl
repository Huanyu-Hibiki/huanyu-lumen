struct WebcamUniforms {
    frame: vec4<f32>, // xy: target size px, z: corner radius px, w: uv_scale_x (<=0 -> 1.0)
    pip: vec4<f32>,   // xy: pip origin uv, zw: pip size uv
    fill: vec4<f32>,  // xyz: placeholder linear rgb, w: has_video (0/1)
    flags: vec4<f32>, // x: mirror, y: circular, z: has_matte, w: uv_scale_y (<=0 -> 1.0)
};

@group(0) @binding(0) var<uniform> u: WebcamUniforms;
@group(0) @binding(1) var cam_y: texture_2d<f32>;
@group(0) @binding(2) var cam_uv: texture_2d<f32>;
@group(0) @binding(3) var cam_matte: texture_2d<f32>;
@group(0) @binding(4) var lin_smp: sampler;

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
    let origin_px = u.pip.xy * u.frame.xy;
    let size_px = u.pip.zw * u.frame.xy;
    let centre_px = origin_px + size_px * 0.5;
    var shape_d = 0.0;
    if (u.flags.y > 0.5) {
        let radius = min(size_px.x, size_px.y) * 0.5;
        shape_d = length(in.pos.xy - centre_px) - radius;
    } else {
        let r = min(u.frame.z, min(size_px.x, size_px.y) * 0.5);
        let half_inner = max((size_px - vec2<f32>(2.0 * r)) * 0.5, vec2<f32>(0.0));
        let q = abs(in.pos.xy - centre_px) - half_inner;
        shape_d = length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
    }
    let shape_alpha = saturate(0.5 - shape_d);
    if (shape_alpha <= 0.0) {
        return vec4<f32>(0.0);
    }

    if (u.fill.w < 0.5) {
        return vec4<f32>(u.fill.xyz * shape_alpha, shape_alpha);
    }

    var local_uv = clamp((in.pos.xy - origin_px) / max(size_px, vec2<f32>(1.0)), vec2<f32>(0.0), vec2<f32>(1.0));
    let uv_scale = vec2<f32>(
        select(1.0, u.frame.w, u.frame.w > 0.0),
        select(1.0, u.flags.w, u.flags.w > 0.0),
    );
    local_uv = vec2<f32>(0.5) + (local_uv - vec2<f32>(0.5)) * uv_scale;
    if (u.flags.x > 0.5) {
        local_uv.x = 1.0 - local_uv.x;
    }
    let y_raw = textureSampleLevel(cam_y, lin_smp, local_uv, 0.0).r;
    let cbr = textureSampleLevel(cam_uv, lin_smp, local_uv, 0.0).rg;
    let y = (y_raw - 16.0 / 255.0) * (255.0 / 219.0);
    let cb = (cbr.x - 128.0 / 255.0) * (255.0 / 224.0);
    let cr = (cbr.y - 128.0 / 255.0) * (255.0 / 224.0);
    let rgb = clamp(
        vec3<f32>(
            y + 1.5748 * cr,
            y - 0.1873 * cb - 0.4681 * cr,
            y + 1.8556 * cb,
        ),
        vec3<f32>(0.0),
        vec3<f32>(1.0),
    );
    let lin = vec3<f32>(srgb_to_linear(rgb.r), srgb_to_linear(rgb.g), srgb_to_linear(rgb.b));
    var alpha = shape_alpha;
    if (u.flags.z > 0.5) {
        alpha = alpha * textureSampleLevel(cam_matte, lin_smp, local_uv, 0.0).r;
    }
    return vec4<f32>(lin * alpha, alpha);
}
