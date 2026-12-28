struct AnnotationUniforms {
    frame: vec4<f32>, // xy: target px, z: card corner radius px, w: kind
    card: vec4<f32>,  // xy: card origin uv, zw: card size uv
    zoom: vec4<f32>,  // xy: viewport crop centre (source uv), zw: scale_x, scale_y
    rect: vec4<f32>,  // box [x,y,w,h] | arrow [x0,y0,x1,y1] in source uv
    color: vec4<f32>, // rgb linear light, a: strength
    video: vec4<f32>, // xy: source video width/height px, zw: reserved
};

@group(0) @binding(0) var<uniform> u: AnnotationUniforms;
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

fn sample_nv12_linear(uv_in: vec2<f32>) -> vec3<f32> {
    let uv = clamp(uv_in, vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 1.0));
    let y_raw = textureSampleLevel(y_tex, lin_smp, uv, 0.0).r;
    let cbr = textureSampleLevel(uv_tex, lin_smp, uv, 0.0).rg;
    let y = (y_raw - 16.0 / 255.0) * (255.0 / 219.0);
    let cb = (cbr.x - 128.0 / 255.0) * (255.0 / 224.0);
    let cr = (cbr.y - 128.0 / 255.0) * (255.0 / 224.0);
    let rgb = clamp(
        vec3<f32>(
            y + 1.5748 * cr,
            y - 0.1873 * cb - 0.4681 * cr,
            y + 1.8556 * cb,
        ),
        vec3<f32>(0.0, 0.0, 0.0),
        vec3<f32>(1.0, 1.0, 1.0),
    );
    return vec3<f32>(
        srgb_to_linear(rgb.r),
        srgb_to_linear(rgb.g),
        srgb_to_linear(rgb.b),
    );
}

fn sd_round_box(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - (b - vec2<f32>(r));
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

fn sd_segment(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-4), 0.0, 1.0);
    return length(pa - ba * h);
}

fn src_to_px(src_uv: vec2<f32>) -> vec2<f32> {
    let uv_card = (src_uv - u.zoom.xy) * u.zoom.zw + vec2<f32>(0.5, 0.5);
    return (u.card.xy + uv_card * u.card.zw) * u.frame.xy;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let card_origin_px = u.card.xy * u.frame.xy;
    let card_size_px = u.card.zw * u.frame.xy;
    let card_centre_px = card_origin_px + card_size_px * 0.5;
    let card_d = sd_round_box(in.pos.xy - card_centre_px, card_size_px * 0.5, u.frame.z);
    let card_alpha = saturate(0.5 - card_d);
    if (card_alpha <= 0.0) {
        return vec4<f32>(0.0);
    }

    let uv = in.pos.xy / max(u.frame.xy, vec2<f32>(1.0));
    let uv_card = (uv - u.card.xy) / max(u.card.zw, vec2<f32>(1e-4));
    let uv_src = u.zoom.xy + (uv_card - vec2<f32>(0.5, 0.5)) / max(u.zoom.zw, vec2<f32>(1e-4));
    let kind = u32(round(u.frame.w));

    if (kind == 0u || kind == 1u || kind == 2u) {
        let p0 = src_to_px(u.rect.xy);
        let p1 = src_to_px(u.rect.xy + u.rect.zw);
        let bsize = max(p1 - p0, vec2<f32>(1.0, 1.0));
        let bcentre = (p0 + p1) * 0.5;
        let radius = select(0.0, min(6.0, min(bsize.x, bsize.y) * 0.25), kind == 2u);
        let d = sd_round_box(in.pos.xy - bcentre, bsize * 0.5, radius);
        let inside_a = saturate(0.5 - d);
        if (inside_a <= 0.0) {
            return vec4<f32>(0.0);
        }

        if (kind == 0u) {
            // 5x5 Gaussian blur on NV12 planes in source UV space.
            let step_uv = vec2<f32>(0.002 + 0.008 * u.color.w);
            var w = array<f32, 5>(1.0, 4.0, 6.0, 4.0, 1.0);
            var sum = vec3<f32>(0.0, 0.0, 0.0);
            for (var iy = -2; iy <= 2; iy = iy + 1) {
                for (var ix = -2; ix <= 2; ix = ix + 1) {
                    let wt = w[iy + 2] * w[ix + 2] / 256.0;
                    let off = vec2<f32>(f32(ix), f32(iy)) * step_uv;
                    sum = sum + sample_nv12_linear(uv_src + off) * wt;
                }
            }
            let a = inside_a * card_alpha;
            return vec4<f32>(sum * a, a);
        }

        if (kind == 1u) {
            // Block mosaic aligned to source screen coordinates.
            let cells_x = mix(96.0, 24.0, u.color.w);
            let cells_y = max(4.0, cells_x * (u.video.y / max(u.video.x, 1.0)));
            let grid = vec2<f32>(cells_x, cells_y);
            let block_uv = (floor(uv_src * grid) + vec2<f32>(0.5, 0.5)) / grid;
            let lin = sample_nv12_linear(block_uv);
            let a = inside_a * card_alpha;
            return vec4<f32>(lin * a, a);
        }

        // Highlight box: soft translucent fill + crisp strength-scaled inner border.
        let half_bw = min(1.0 + 4.5 * u.color.w, min(bsize.x, bsize.y) * 0.25);
        let border_a = saturate(0.5 - (abs(d + half_bw) - half_bw)) * 0.95;
        let fill_a = inside_a * 0.14;
        let a = (border_a + fill_a * (1.0 - border_a)) * card_alpha;
        return vec4<f32>(u.color.rgb * a, a);
    }

    // Arrow primitive: shaft + triangular arrowhead with subtle dark halo.
    let p0 = src_to_px(u.rect.xy);
    let p1 = src_to_px(u.rect.zw);
    let delta = p1 - p0;
    let len = max(length(delta), 1.0);
    let dir = delta / len;
    let perp = vec2<f32>(-dir.y, dir.x);
    let head_len = min(len * 0.65, 14.0 + 18.0 * u.color.w);
    let head_hw = head_len * 0.45;
    let base = p1 - dir * head_len;
    let half_w = 1.2 + 4.8 * u.color.w;
    let d_shaft = sd_segment(in.pos.xy, p0, base) - half_w;

    let rel = in.pos.xy - base;
    let q = vec2<f32>(dot(rel, dir), abs(dot(rel, perp)));
    let side_n = normalize(vec2<f32>(head_hw, head_len));
    let d_head = max(-q.x, dot(q - vec2<f32>(head_len, 0.0), side_n));
    let d = min(d_shaft, d_head);

    let fill_a = saturate(0.5 - d);
    let halo_a = saturate(0.5 - (d - 1.5)) * 0.55;
    let out_a = (fill_a + halo_a * (1.0 - fill_a)) * card_alpha;
    return vec4<f32>(u.color.rgb * (fill_a * card_alpha), out_a);
}
