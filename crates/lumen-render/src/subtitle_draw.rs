//! Premultiplied alpha blending and rounded-pill raster helpers for `subtitle.rs`.

pub(crate) fn blend_premul(dst: &mut [f32; 4], src_srgb: [f32; 4], coverage: f32) {
    let sa = (src_srgb[3] * coverage).clamp(0.0, 1.0);
    let inv = 1.0 - sa;
    dst[0] = src_srgb[0] * sa + dst[0] * inv;
    dst[1] = src_srgb[1] * sa + dst[1] * inv;
    dst[2] = src_srgb[2] * sa + dst[2] * inv;
    dst[3] = sa + dst[3] * inv;
}

pub(crate) fn draw_rounded_rect(
    canvas: &mut [[f32; 4]],
    cw: u32,
    ch: u32,
    rect: [f32; 4],
    radius: f32,
    color: [f32; 4],
) {
    let [rx, ry, rw, rh] = rect;
    let x0 = (rx.floor() as i32 - 1).max(0) as u32;
    let y0 = (ry.floor() as i32 - 1).max(0) as u32;
    let x1 = ((rx + rw).ceil() as i32 + 1).min(cw as i32).max(0) as u32;
    let y1 = ((ry + rh).ceil() as i32 + 1).min(ch as i32).max(0) as u32;
    let hw = rw * 0.5;
    let hh = rh * 0.5;
    let r = radius.min(hw).min(hh).max(0.0);
    let cx = rx + hw;
    let cy = ry + hh;
    for y in y0..y1 {
        let py = y as f32 + 0.5;
        for x in x0..x1 {
            let px = x as f32 + 0.5;
            let qx = (px - cx).abs() - (hw - r);
            let qy = (py - cy).abs() - (hh - r);
            let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
            let inside = qx.max(qy).min(0.0);
            let sdf = outside + inside - r;
            let cov = (0.5 - sdf).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_premul(
                    &mut canvas[y as usize * cw as usize + x as usize],
                    color,
                    cov,
                );
            }
        }
    }
}
