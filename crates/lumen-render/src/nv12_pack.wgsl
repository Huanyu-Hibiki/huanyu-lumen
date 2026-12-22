struct Nv12Params {
    width: u32,
    height: u32,
    _pad0: u32,
    _pad1: u32,
}

@group(0) @binding(0) var<uniform> params: Nv12Params;
@group(0) @binding(1) var src_tex: texture_2d<f32>;
@group(0) @binding(2) var<storage, read_write> out_words: array<u32>;

fn to_byte(v: f32) -> u32 {
    return u32(clamp(floor(v + 0.5), 0.0, 255.0));
}

fn pack4(b0: u32, b1: u32, b2: u32, b3: u32) -> u32 {
    return b0 | (b1 << 8u) | (b2 << 16u) | (b3 << 24u);
}

fn luma_byte(rgb: vec3<f32>) -> u32 {
    return to_byte(16.0 + 219.0 * dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722)));
}

fn chroma_pair(rgb: vec3<f32>) -> vec2<u32> {
    let cb = to_byte(128.0 + 224.0 * dot(rgb, vec3<f32>(-0.1146, -0.3854, 0.5)));
    let cr = to_byte(128.0 + 224.0 * dot(rgb, vec3<f32>(0.5, -0.4542, -0.0458)));
    return vec2<u32>(cb, cr);
}

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let row_words = params.width / 4u;
    if (gid.x >= row_words || gid.y >= params.height / 2u) {
        return;
    }
    let x0 = i32(gid.x * 4u);
    let y0 = i32(gid.y * 2u);

    // src_tex uses an Rgba8Unorm view over the Rgba8UnormSrgb target so
    // textureLoad yields raw sRGB R'G'B' values in [0, 1].
    let p00 = textureLoad(src_tex, vec2<i32>(x0, y0), 0).rgb;
    let p01 = textureLoad(src_tex, vec2<i32>(x0 + 1, y0), 0).rgb;
    let p02 = textureLoad(src_tex, vec2<i32>(x0 + 2, y0), 0).rgb;
    let p03 = textureLoad(src_tex, vec2<i32>(x0 + 3, y0), 0).rgb;
    let p10 = textureLoad(src_tex, vec2<i32>(x0, y0 + 1), 0).rgb;
    let p11 = textureLoad(src_tex, vec2<i32>(x0 + 1, y0 + 1), 0).rgb;
    let p12 = textureLoad(src_tex, vec2<i32>(x0 + 2, y0 + 1), 0).rgb;
    let p13 = textureLoad(src_tex, vec2<i32>(x0 + 3, y0 + 1), 0).rgb;

    let top_row = (gid.y * 2u) * row_words + gid.x;
    let bot_row = top_row + row_words;
    out_words[top_row] = pack4(
        luma_byte(p00),
        luma_byte(p01),
        luma_byte(p02),
        luma_byte(p03),
    );
    out_words[bot_row] = pack4(
        luma_byte(p10),
        luma_byte(p11),
        luma_byte(p12),
        luma_byte(p13),
    );

    let uv0 = chroma_pair((p00 + p01 + p10 + p11) * 0.25);
    let uv1 = chroma_pair((p02 + p03 + p12 + p13) * 0.25);
    let uv_idx = params.height * row_words + gid.y * row_words + gid.x;
    out_words[uv_idx] = pack4(uv0.x, uv0.y, uv1.x, uv1.y);
}
