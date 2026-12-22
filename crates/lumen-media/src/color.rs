//! RGB8/RGBA8 → NV12 conversion in BT.709 limited range (the product's colour pipeline, T5).
//!
//! NV12 layout: a `width x height` Y plane followed by an interleaved `width/2 x height/2`
//! CbCr plane where each chroma sample is the average of its 2x2 pixel block.

/// Converts an RGBA8 buffer (`width * height * 4` bytes) into NV12.
pub fn rgba_to_nv12(rgba: &[u8], width: usize, height: usize) -> Vec<u8> {
    packed_rgb_to_nv12::<4>(rgba, width, height)
}

/// Converts an RGB8 buffer (`width * height * 3` bytes) into NV12.
pub fn rgb_to_nv12(rgb: &[u8], width: usize, height: usize) -> Vec<u8> {
    packed_rgb_to_nv12::<3>(rgb, width, height)
}

/// Converts a BGRA8 buffer into NV12 — the WGC capture path (slice ③).
///
/// Fixed-point BT.709 limited-range coefficients (×1024, truncating shifts)
/// replace the float reference above: the capture loop must sustain 60 Hz at
/// 1440p, and the ±2 LSB difference against the f32 math is invisible after
/// H.264 (the export pipeline keeps the float path for its SSIM gate).
pub fn bgra_to_nv12(bgra: &[u8], width: usize, height: usize) -> Vec<u8> {
    assert_eq!(
        bgra.len(),
        width * height * 4,
        "buffer length must be width * height * 4"
    );
    assert!(
        width % 2 == 0 && height % 2 == 0,
        "NV12 needs even dimensions"
    );

    let mut out = vec![0_u8; width * height * 3 / 2];
    // Per-channel luma coefficients: 219 * (0.2126, 0.7152, 0.0722) / 255 * 1024.
    for (i, dst) in out.iter_mut().enumerate().take(width * height) {
        let px = i * 4;
        let (b, g, r) = (bgra[px] as i32, bgra[px + 1] as i32, bgra[px + 2] as i32);
        *dst = (16 + ((187 * r + 628 * g + 63 * b) >> 10)).clamp(0, 255) as u8;
    }
    let (half_w, half_h) = (width / 2, height / 2);
    for by in 0..half_h {
        for bx in 0..half_w {
            let (mut cb, mut cr) = (0_i32, 0_i32);
            for dy in 0..2 {
                for dx in 0..2 {
                    let i = ((by * 2 + dy) * width + bx * 2 + dx) * 4;
                    let (b, g, r) = (bgra[i] as i32, bgra[i + 1] as i32, bgra[i + 2] as i32);
                    // 224 * (-0.1146, -0.3854, 0.5) / 255 * 1024.
                    cb += -103 * r - 347 * g + 450 * b;
                    // 224 * (0.5, -0.4542, -0.0458) / 255 * 1024.
                    cr += 450 * r - 409 * g - 41 * b;
                }
            }
            let o = width * height + (by * half_w + bx) * 2;
            out[o] = (128 + (cb >> 12)).clamp(0, 255) as u8;
            out[o + 1] = (128 + (cr >> 12)).clamp(0, 255) as u8;
        }
    }
    out
}

fn packed_rgb_to_nv12<const BPP: usize>(buf: &[u8], width: usize, height: usize) -> Vec<u8> {
    assert_eq!(
        buf.len(),
        width * height * BPP,
        "buffer length must be width * height * {BPP}"
    );
    assert!(
        width % 2 == 0 && height % 2 == 0,
        "NV12 needs even dimensions"
    );

    let mut out = vec![0_u8; width * height * 3 / 2];
    for (i, dst) in out.iter_mut().enumerate().take(width * height) {
        let px = i * BPP;
        *dst = luma(buf[px], buf[px + 1], buf[px + 2])
            .round()
            .clamp(0.0, 255.0) as u8;
    }
    let (half_w, half_h) = (width / 2, height / 2);
    for by in 0..half_h {
        for bx in 0..half_w {
            let (mut cb, mut cr) = (0.0_f32, 0.0_f32);
            for dy in 0..2 {
                for dx in 0..2 {
                    let i = ((by * 2 + dy) * width + bx * 2 + dx) * BPP;
                    cb += chroma_blue(buf[i], buf[i + 1], buf[i + 2]);
                    cr += chroma_red(buf[i], buf[i + 1], buf[i + 2]);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bgra_fast_path_stays_within_two_lsb_of_the_float_reference() {
        // A gradient sweep exercises many channel combinations.
        let (w, h) = (16_u32, 16_u32);
        let mut bgra = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                bgra.push(((x * 255) / (w - 1)) as u8);
                bgra.push(((y * 255) / (h - 1)) as u8);
                bgra.push((x.wrapping_mul(y)) as u8);
                bgra.push(255);
            }
        }
        // Reorder to RGBA and run the float reference (the export path).
        let mut rgba = bgra.clone();
        for px in rgba.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
        let fast = bgra_to_nv12(&bgra, w as usize, h as usize);
        let reference = rgba_to_nv12(&rgba, w as usize, h as usize);
        assert_eq!(fast.len(), reference.len());
        let max_diff = fast
            .iter()
            .zip(reference.iter())
            .map(|(a, b)| (*a as i32 - *b as i32).abs())
            .max()
            .unwrap();
        assert!(
            max_diff <= 2,
            "fixed-point must stay within ±2 LSB, got {max_diff}"
        );
    }

    #[test]
    fn bgra_known_colors_map_to_known_nv12() {
        let mut bgra = vec![0_u8; 4 * 2 * 2];
        // BGRA byte order: pure blue top-left pixel, pure green for the rest.
        for px in bgra[..4].chunks_exact_mut(4) {
            px[0] = 255;
        }
        for px in bgra[4..].chunks_exact_mut(4) {
            px[1] = 255;
        }
        let nv12 = bgra_to_nv12(&bgra, 2, 2);
        // Layout: Y plane (4 px) then UV plane (1 sample). BT.709 limited
        // luma: blue ≈ 32, green ≈ 173.
        assert_eq!(nv12[0], 31, "blue luma");
        assert_eq!(nv12[1], 172, "green luma");
        // Chroma (blue + 3×green block), hand-computed: Cb 91 / Cr 49.
        assert_eq!(nv12[4], 91, "Cb");
        assert_eq!(nv12[5], 49, "Cr");
    }
}
