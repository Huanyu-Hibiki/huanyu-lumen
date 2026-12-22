struct BgUniforms {
    stop_a: vec4<f32>, // linear RGB (sRGB-encoded hex decoded on CPU)
    stop_b: vec4<f32>,
    geom: vec4<f32>,   // x: angle radians (CSS convention), y: width, z: height
};

@group(0) @binding(0) var<uniform> u: BgUniforms;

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
    let uv = in.pos.xy / u.geom.yz;
    let a = u.geom.x;
    // CSS gradient direction in y-down UV space: t spans the projection of the
    // pixel onto the gradient axis (0 = stop A edge, 1 = stop B edge).
    let dir = vec2<f32>(sin(a), -cos(a));
    let t = clamp(dot(uv - vec2<f32>(0.5, 0.5), dir) + 0.5, 0.0, 1.0);
    // Blend in linear space; the Rgba8UnormSrgb target applies the sRGB encode.
    let rgb = mix(u.stop_a.rgb, u.stop_b.rgb, vec3<f32>(t));
    return vec4<f32>(rgb, 1.0);
}
