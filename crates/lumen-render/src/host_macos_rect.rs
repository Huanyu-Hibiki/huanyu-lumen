//! Pure coordinate math and size packing helpers for macOS preview slots.

#![cfg(target_os = "macos")]

fn sanitize_f64(v: f64) -> f64 {
    if v.is_finite() { v } else { 0.0 }
}

pub(crate) fn pack_size(w: u32, h: u32) -> u64 {
    (u64::from(w) << 32) | u64::from(h)
}

pub(crate) fn unpack_size(packed: u64) -> (u32, u32) {
    ((packed >> 32) as u32, (packed & 0xFFFF_FFFF) as u32)
}

/// Maps a DOM slot `(dom_x, dom_y, dom_w, dom_h)` (CSS pt) into AppKit
/// `NSView.frame` `[x, y, w, h]` anchored to `layout_rect`, snapped to physical px.
pub fn dom_slot_to_appkit_rect(
    layout_rect: [f64; 4],
    content_flipped: bool,
    backing_scale: f64,
    dom_x: f64,
    dom_y: f64,
    dom_w: f64,
    dom_h: f64,
) -> ([f64; 4], u32, u32) {
    let scale = if backing_scale.is_finite() && backing_scale > 0.0 {
        backing_scale
    } else {
        1.0
    };
    let (lx, ly, lh) = (
        sanitize_f64(layout_rect[0]),
        sanitize_f64(layout_rect[1]),
        sanitize_f64(layout_rect[3]),
    );
    let (dx, dy) = (sanitize_f64(dom_x), sanitize_f64(dom_y));
    let (dw, dh) = (sanitize_f64(dom_w).max(0.0), sanitize_f64(dom_h).max(0.0));
    let (exp_px, exp_py) = ((dx * scale).round(), (dy * scale).round());
    let exp_pw = (dw * scale).round().clamp(1.0, f64::from(u32::MAX));
    let exp_ph = (dh * scale).round().clamp(1.0, f64::from(u32::MAX));
    let (log_x, log_y_top, log_w, log_h) = (
        lx + exp_px / scale,
        exp_py / scale,
        exp_pw / scale,
        exp_ph / scale,
    );
    let ns_y = if content_flipped {
        ly + log_y_top
    } else {
        (ly + lh) - (log_y_top + log_h)
    };
    ([log_x, ns_y, log_w, log_h], exp_pw as u32, exp_ph as u32)
}
