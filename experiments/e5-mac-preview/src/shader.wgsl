struct Uniforms {
    time_sec: f32,
    drag_x: f32,
    drag_y: f32,
    aspect: f32,
};

@group(0) @binding(0)
var<uniform> u: Uniforms;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(-1.0,  1.0),
        vec2<f32>( 3.0,  1.0),
    );
    let p = positions[vid];
    var out: VsOut;
    out.pos = vec4<f32>(p, 0.0, 1.0);
    out.uv = vec2<f32>((p.x + 1.0) * 0.5, (1.0 - p.y) * 0.5);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let uv = in.uv;
    // Vivid animated gradient background so transparent see-through is unmistakable.
    let wave = 0.5 + 0.5 * sin(u.time_sec * 2.2 + uv.x * 5.0 + uv.y * 3.0);
    let c1 = vec3<f32>(0.08, 0.35, 0.85);
    let c2 = vec3<f32>(0.90, 0.22, 0.58);
    let c3 = vec3<f32>(0.12, 0.82, 0.65);
    var col = mix(c1, c2, uv.x);
    col = mix(col, c3, wave * 0.45);

    // Moving vertical scanline to visually confirm 60fps smoothness.
    let scan_x = fract(u.time_sec * 0.35);
    let scan = smoothstep(0.012, 0.0, abs(uv.x - scan_x));
    col = mix(col, vec3<f32>(1.0, 0.96, 0.65), scan * 0.85);

    // 4-corner calibration marks (16px-ish in normalized UV) for alignment verification.
    let corner_x = min(uv.x, 1.0 - uv.x);
    let corner_y = min(uv.y, 1.0 - uv.y);
    if (corner_x < 0.015 && corner_y < 0.025) {
        col = vec3<f32>(1.0, 1.0, 0.0);
    }

    // Drag crosshair controlled by JS drag events.
    let dx = (uv.x - u.drag_x) * u.aspect;
    let dy = uv.y - u.drag_y;
    let dist = sqrt(dx * dx + dy * dy);
    let ring = smoothstep(0.032, 0.026, abs(dist - 0.045));
    let cross_h = smoothstep(0.004, 0.0, abs(dy)) * step(abs(dx), 0.09);
    let cross_v = smoothstep(0.004, 0.0, abs(dx)) * step(abs(dy), 0.09);
    let marker = max(ring, max(cross_h, cross_v));
    col = mix(col, vec3<f32>(1.0, 1.0, 1.0), marker);

    return vec4<f32>(col, 1.0);
}
