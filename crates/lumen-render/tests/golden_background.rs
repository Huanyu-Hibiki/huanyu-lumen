//! Golden-image regression for the `SurfaceHost` seam, slice 1 (background pass).
//!
//! Independent truth source:
//! 1. Background literal comes from the standard sample script canvas
//!    (`xtask/src/sample/package.rs`): gradient `#131b2e` → `#090d17`.
//! 2. Expected sRGB bytes below were computed by hand (f64 reference:
//!    sRGB → linear, linear mix at t, linear → sRGB), NOT by calling any
//!    crate code. Shader maths runs in f32, so every probe carries ±1 LSB.
//!    Probes sample pixel centres, i.e. t = (y + 0.5) / 1080.
//!
//! Catches: GPU context/pipeline assembly regressions, wrong gradient
//! direction (A/B swap ⇒ Δ ≥ 10), colour-space bugs (sRGB-space blend or
//! double-encode ⇒ Δ ≥ 2 on mid probes), readback row-padding errors.
//! Misses: passes 2–4 composition (later slices), live-surface parity.

use lumen_ir::{Background, BackgroundKind, Canvas};
use lumen_render::{FrameComposer, FrameInput, OffscreenHeadlessHost, SurfaceHost, ZoomState};

fn sample_canvas() -> Canvas {
    Canvas {
        width: 1920,
        height: 1080,
        fps: 60,
        aspect: "16:9".into(),
        background: Background {
            kind: BackgroundKind::Gradient,
            angle_deg: 180, // CSS "to bottom": stop A at top, stop B at bottom
            stops: vec!["#131b2e".into(), "#090d17".into()],
        },
        padding_ratio: 0.06,
        corner_radius_px: 16.0,
        shadow_intensity: 0.35,
        framing_mode: None,
    }
}

#[test]
fn offscreen_host_composes_gradient_background_golden() {
    let mut composer = FrameComposer::new_headless().expect("headless GPU context");
    let mut host = OffscreenHeadlessHost::new(1920, 1080);
    host.render_frame(
        &mut composer,
        &FrameInput {
            canvas: &sample_canvas(),
            video: None,
            zoom: ZoomState::default(),
            viewport: None,
            cursor: None,
            webcam: None,
            camera_video: None,
            camera_matte: None,
            annotations: &[],
            subtitle: None,
        },
    )
    .expect("compose background pass");
    let rgba = host.readback_rgba().expect("offscreen readback");

    assert_eq!(rgba.len(), (1920 * 1080 * 4) as usize, "RGBA8 size");

    let px = |x: u32, y: u32| -> [u8; 4] {
        let i = ((y * 1920 + x) * 4) as usize;
        [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
    };
    let expect = |actual: [u8; 4], want: [u8; 3], what: &str| {
        for c in 0..3 {
            let delta = (actual[c] as i32 - want[c] as i32).abs();
            assert!(
                delta <= 1,
                "{what}: channel {c} got {} want {} (Δ{delta})",
                actual[c],
                want[c]
            );
        }
        assert_eq!(actual[3], 255, "{what}: alpha must be opaque");
    };

    // Vertical gradient anchors and quarter points (hand-computed f64 table).
    expect(px(960, 0), [19, 27, 46], "t=0.00 top centre");
    expect(px(960, 270), [17, 24, 41], "t=0.25");
    expect(px(960, 540), [15, 21, 36], "t=0.50 centre");
    expect(px(960, 810), [12, 17, 30], "t=0.75");
    expect(px(960, 1079), [9, 13, 23], "t=1.00 bottom centre");

    // Vertically uniform: corners match their row anchors.
    expect(px(0, 0), [19, 27, 46], "t=0.00 top left");
    expect(px(1919, 0), [19, 27, 46], "t=0.00 top right");
    expect(px(0, 1079), [9, 13, 23], "t=1.00 bottom left");
    expect(px(1919, 1079), [9, 13, 23], "t=1.00 bottom right");
}
