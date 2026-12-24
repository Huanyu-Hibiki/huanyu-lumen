//! macOS `MacMetalSurfaceHost` seam contract tests (M3-2 slice ③).
//!
//! Independent truth sources: E5'-Mac empirical geometry on Apple M5 Retina 2x
//! (`contentLayoutRect` = 1240×748 under a 32pt macOS 26 titlebar, AppKit
//! unflipped bottom-left origin) and null-handle error safety.

#![cfg(target_os = "macos")]

use lumen_render::{MacMetalSurfaceHost, RenderError, dom_slot_to_appkit_rect};

#[test]
fn mac_metal_host_rejects_null_ns_window_cleanly() {
    let res = MacMetalSurfaceHost::new(0);
    assert!(matches!(res, Err(RenderError::Window(_))));
}

#[test]
fn dom_slot_to_appkit_rect_anchors_to_content_layout_rect_and_snaps_physical_px() {
    // E5'-Mac verified case: 1240x780 window, 32pt titlebar -> contentLayoutRect = (0, 0, 1240, 748),
    // unflipped AppKit coordinates, 2x Retina backingScaleFactor.
    // DOM slot: x=116.890625, y=60.0, w=1006.21875, h=566.0
    // Expected snapped physical px: x=234, y_top=120, w=2012, h=1132
    // Expected AppKit unflipped frame: x=117.0, y = 748.0 - (60.0 + 566.0) = 122.0, w=1006.0, h=566.0
    let (frame, phys_w, phys_h) = dom_slot_to_appkit_rect(
        [0.0, 0.0, 1240.0, 748.0],
        false,
        2.0,
        116.890625,
        60.0,
        1006.21875,
        566.0,
    );
    assert_eq!((phys_w, phys_h), (2012, 1132));
    assert!((frame[0] - 117.0).abs() < 1e-9);
    assert!((frame[1] - 122.0).abs() < 1e-9);
    assert!((frame[2] - 1006.0).abs() < 1e-9);
    assert!((frame[3] - 566.0).abs() < 1e-9);

    // Flipped coordinate system variant must place y from top of layout rect.
    let (flipped_frame, fw, fh) = dom_slot_to_appkit_rect(
        [0.0, 32.0, 1240.0, 748.0],
        true,
        2.0,
        10.0,
        20.0,
        400.0,
        225.0,
    );
    assert_eq!((fw, fh), (800, 450));
    assert!((flipped_frame[0] - 10.0).abs() < 1e-9);
    assert!((flipped_frame[1] - 52.0).abs() < 1e-9);
}

#[test]
fn dom_slot_to_appkit_rect_sanitizes_non_finite_coordinates() {
    let (frame, pw, ph) = dom_slot_to_appkit_rect(
        [0.0, 0.0, 1240.0, 748.0],
        false,
        2.0,
        f64::NAN,
        f64::INFINITY,
        f64::NAN,
        f64::NEG_INFINITY,
    );
    assert!(frame.iter().all(|v| v.is_finite()), "frame={frame:?}");
    assert_eq!((pw, ph), (1, 1));
}
