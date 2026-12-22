struct CursorUniforms {
    frame: vec4<f32>, // xy: target size px, z: corner radius px, w: ripple progress (<0 = none)
    cursor: vec4<f32>, // xy: cursor position px (card space), z: size_scale
    card: vec4<f32>,  // xy: card origin uv, zw: card size uv
};

@group(0) @binding(0) var<uniform> u: CursorUniforms;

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

fn card_alpha(pos: vec2<f32>) -> f32 {
    let origin_px = u.card.xy * u.frame.xy;
    let size_px = u.card.zw * u.frame.xy;
    let centre_px = origin_px + size_px * 0.5;
    let half_inner = (size_px - vec2<f32>(2.0 * u.frame.z)) * 0.5;
    let q = abs(pos - centre_px) - half_inner;
    let d = length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - u.frame.z;
    return saturate(0.5 - d);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    // Overlay design constants: white disc r=6·ss, dark outline to 10·ss,
    // click ripple ring 12→60 px (3 px band, α = 1−p). Blended in linear
    // light, clipped to the card, composited premultiplied over the stage.
    let ss = u.cursor.z;
    let d = length(in.pos.xy - u.cursor.xy);

    var acc_rgb = vec3<f32>(0.0, 0.0, 0.0);
    var acc_a = 0.0;

    let a_o = saturate(d - 5.5 * ss) * saturate(10.5 * ss - d);
    acc_a = 1.0 - (1.0 - acc_a) * (1.0 - a_o);

    let a_d = saturate(6.5 * ss - d);
    acc_rgb = acc_rgb * (1.0 - a_d) + vec3<f32>(1.0, 1.0, 1.0) * a_d;
    acc_a = 1.0 - (1.0 - acc_a) * (1.0 - a_d);

    if (u.frame.w >= 0.0) {
        let ring_r = 12.0 + u.frame.w * 48.0;
        let a_r = (1.0 - u.frame.w) * saturate(2.0 - abs(d - ring_r));
        acc_rgb = acc_rgb * (1.0 - a_r) + vec3<f32>(1.0, 1.0, 1.0) * a_r;
        acc_a = 1.0 - (1.0 - acc_a) * (1.0 - a_r);
    }

    let a_card = card_alpha(in.pos.xy);
    return vec4<f32>(acc_rgb * a_card, acc_a * a_card);
}
