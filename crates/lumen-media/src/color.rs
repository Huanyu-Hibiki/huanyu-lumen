//! RGB8/RGBA8 → NV12 conversion in BT.709 limited range (the product's colour pipeline, T5).
//!
//! NV12 layout: a `width x height` Y plane followed by an interleaved `width/2 x height/2`
//! CbCr plane where each chroma sample is the average of its 2x2 pixel block.

/// Converts an RGBA8 buffer (`width * height * 4` bytes, as rendered by the
/// composer readback) into NV12. Panics when the dimensions are odd or the
/// buffer length does not match.
pub fn rgba_to_nv12(rgba: &[u8], width: usize, height: usize) -> Vec<u8> {
    assert_eq!(
        rgba.len(),
        width * height * 4,
        "RGBA buffer length must be width * height * 4"
    );
    assert!(
        width % 2 == 0 && height % 2 == 0,
        "NV12 needs even dimensions"
    );

    let mut out = vec![0_u8; width * height * 3 / 2];
    for i in 0..width * height {
        out[i] = luma(rgba[i * 4], rgba[i * 4 + 1], rgba[i * 4 + 2])
            .round()
            .clamp(0.0, 255.0) as u8;
    }
    let (half_w, half_h) = (width / 2, height / 2);
    for by in 0..half_h {
        for bx in 0..half_w {
            let (mut cb, mut cr) = (0.0_f32, 0.0_f32);
            for dy in 0..2 {
                for dx in 0..2 {
                    let i = ((by * 2 + dy) * width + bx * 2 + dx) * 4;
                    cb += chroma_blue(rgba[i], rgba[i + 1], rgba[i + 2]);
                    cr += chroma_red(rgba[i], rgba[i + 1], rgba[i + 2]);
                }
            }
            let o = width * height + (by * half_w + bx) * 2;
            out[o] = (cb / 4.0).round().clamp(0.0, 255.0) as u8;
            out[o + 1] = (cr / 4.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

/// Converts an RGB8 buffer (`width * height * 3` bytes) into NV12. Panics when the
/// dimensions are odd or the buffer length does not match.
pub fn rgb_to_nv12(rgb: &[u8], width: usize, height: usize) -> Vec<u8> {
    assert_eq!(
        rgb.len(),
        width * height * 3,
        "RGB buffer length must be width * height * 3"
    );
    assert!(
        width % 2 == 0 && height % 2 == 0,
        "NV12 needs even dimensions"
    );

    let mut out = vec![0_u8; width * height * 3 / 2];
    for i in 0..width * height {
        out[i] = luma(rgb[i * 3], rgb[i * 3 + 1], rgb[i * 3 + 2])
            .round()
            .clamp(0.0, 255.0) as u8;
    }
    let (half_w, half_h) = (width / 2, height / 2);
    for by in 0..half_h {
        for bx in 0..half_w {
            let (mut cb, mut cr) = (0.0_f32, 0.0_f32);
            for dy in 0..2 {
                for dx in 0..2 {
                    let i = ((by * 2 + dy) * width + bx * 2 + dx) * 3;
                    cb += chroma_blue(rgb[i], rgb[i + 1], rgb[i + 2]);
                    cr += chroma_red(rgb[i], rgb[i + 1], rgb[i + 2]);
                }
            }
            let o = width * height + (by * half_w + bx) * 2;
            out[o] = (cb / 4.0).round().clamp(0.0, 255.0) as u8;
            out[o + 1] = (cr / 4.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

// Rec. ITU-R BT.709-6 transfer matrix, limited range (16..235 / 16..240).
fn luma(r: u8, g: u8, b: u8) -> f32 {
    let (r, g, b) = (
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
    );
    16.0 + 219.0 * (0.2126 * r + 0.7152 * g + 0.0722 * b)
}

fn chroma_blue(r: u8, g: u8, b: u8) -> f32 {
    let (r, g, b) = (
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
    );
    128.0 + 224.0 * (-0.1146 * r - 0.3854 * g + 0.5 * b)
}

fn chroma_red(r: u8, g: u8, b: u8) -> f32 {
    let (r, g, b) = (
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
    );
    128.0 + 224.0 * (0.5 * r - 0.4542 * g - 0.0458 * b)
}
