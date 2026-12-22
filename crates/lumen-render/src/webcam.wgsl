struct WebcamUniforms {
    frame: vec4<f32>, // xy: target size px, z: corner radius px, w: unused
    pip: vec4<f32>,   // xy: pip origin uv, zw: pip size uv
    fill: vec4<f32>,  // xyz: placeholder colour in linear light
};

@group(0) @binding(0) var<uniform> u: WebcamUniforms;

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

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let origin_px = u.pip.xy * u.frame.xy;
    let size_px = u.pip.zw * u.frame.xy;
    let centre_px = origin_px + size_px * 0.5;
    let half_inner = (size_px - vec2<f32>(2.0 * u.frame.z)) * 0.5;
    let q = abs(in.pos.xy - centre_px) - half_inner;
    let d = length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - u.frame.z;
    let alpha = saturate(0.5 - d);
    return vec4<f32>(u.fill.xyz * alpha, alpha);
}
