//! Golden-image regression for the §6.2 pass 2 (main-screen card) on the
//! `SurfaceHost` seam, slice 2.
//!
//! Independent truth source:
//! 1. NV12 inputs are CPU-built constants; BT.709 full-range YCbCr→R'G'B'
//!    matrix (1.5748 / 1.8556 / −0.1873 / −0.4681) applied by hand in an f64
//!    reference (`uv run python`), sRGB→linear→sRGB continuous (no 8-bit
//!    detour), NOT by calling any crate code. Card probes carry ±1 LSB
//!    (shader f32). Note the reference keeps the same chroma offset chain as
//!    the shader (`code/255 − 0.5`), e.g. "neutral" 128 = +0.00196.
//! 2. Background probes reuse the pass-1 gradient truth (`golden_background.rs`).
//! 3. Card geometry: padding 0.06 → card bbox px [115.2, 64.8]…[1804.8, 1015.2];
//!    corner radius 16 px → corner-circle centre (131.2, 80.8). Probes at
//!    rounded-arc distances 12.7 px (inside, card colour) and 19.8 px
//!    (outside, background) — both ≥ 3 px from the 1 px AA band.
//!
//! Catches: BT.709 matrix/colour-space regressions (YUV↔sRGB swaps ⇒ Δ ≥ 10),
//! NV12 plane upload/stride errors, chroma-upsampling alignment, zoom mapping
//! direction/scale bugs (centre 0.25 vs 0.75 probe pairs), rounded-rect clip.
//! Misses: spring animation feel (pure math lives in `lumen-ir`), soft shadow
//! and motion blur (§6.2 refinements outside the M1-1 plan scope), pass 3/4.

use lumen_ir::{Background, BackgroundKind, Canvas};
use lumen_render::{
    FrameComposer, FrameInput, Nv12Frame, OffscreenHeadlessHost, SurfaceHost, ZoomState,
};

const W: u32 = 1920;
const H: u32 = 1080;
const UV_W: u32 = 960;
const UV_H: u32 = 540;
/// UV rows padded to a 256-byte-aligned stride (960 texels × 2 B = 1920 B
/// → next multiple of 256), as real decoders deliver.
const UV_STRIDE: u32 = 2048;

fn sample_canvas() -> Canvas {
    Canvas {
        width: W,
        height: H,
        fps: 60,
        aspect: "16:9".into(),
        background: Background {
            kind: BackgroundKind::Gradient,
            angle_deg: 180,
            stops: vec!["#131b2e".into(), "#090d17".into()],
        },
        padding_ratio: 0.06,
        corner_radius_px: 16.0,
        shadow_intensity: 0.35,
    }
}

struct SolidNv12 {
    y: Vec<u8>,
    uv: Vec<u8>,
}

fn solid_nv12(y_val: u8, cb: u8, cr: u8) -> SolidNv12 {
    SolidNv12 {
        y: vec![y_val; (W * H) as usize],
        uv: {
            let mut plane = vec![0u8; (UV_STRIDE * UV_H) as usize];
            for row in 0..UV_H {
                for x in 0..UV_W {
                    let i = (row * UV_STRIDE + x * 2) as usize;
                    plane[i] = cb;
                    plane[i + 1] = cr;
                }
            }
            plane
        },
    }
}

fn frame_input<'a>(canvas: &'a Canvas, nv: &'a SolidNv12, zoom: ZoomState) -> FrameInput<'a> {
    FrameInput {
        canvas,
        video: Some(Nv12Frame {
            width: W,
            height: H,
            y: &nv.y,
            y_stride: W,
            uv: &nv.uv,
            uv_stride: UV_STRIDE,
        }),
        zoom,
        cursor: None,
        webcam: None,
    }
}

#[test]
fn main_screen_solid_colour_matches_bt709_golden() {
    let canvas = sample_canvas();
    let nv = solid_nv12(128, 80, 176); // non-neutral chroma ⇒ matrix must fire

    let mut composer = FrameComposer::new_headless().expect("headless GPU context");
    let mut host = OffscreenHeadlessHost::new(W, H);
    host.render_frame(
        &mut composer,
        &frame_input(&canvas, &nv, ZoomState::default()),
    )
    .expect("compose main screen pass");
    let rgba = host.readback_rgba().expect("readback");

    let px = |x: u32, y: u32| -> [u8; 4] {
        let i = ((y * W + x) * 4) as usize;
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

    // Card interior: hand-computed BT.709 f64 table.
    expect(px(960, 540), [204, 114, 40], "card centre");
    expect(px(140, 90), [204, 114, 40], "card inside rounded arc");

    // Outside the card the pass-1 background must survive compositing.
    expect(px(960, 20), [19, 27, 46], "background top strip");
    expect(px(50, 540), [15, 21, 36], "background left strip");
    expect(px(960, 1060), [9, 13, 24], "background bottom strip");
    expect(px(117, 67), [18, 26, 45], "card bbox corner outside arc");
}

#[test]
fn zoom_scale_two_maps_card_to_source_quadrant() {
    let canvas = sample_canvas();
    // Left half luma 64, right half 192; chroma neutral everywhere.
    let mut nv = solid_nv12(64, 128, 128);
    for row in 0..H {
        for x in 960..W {
            nv.y[(row * W + x) as usize] = 192;
        }
    }

    let mut composer = FrameComposer::new_headless().expect("headless GPU context");
    let mut host = OffscreenHeadlessHost::new(W, H);

    let expect = |rgba: &[u8], want: [u8; 3], what: &str| {
        let i = ((540 * W + 960) * 4) as usize;
        for c in 0..3 {
            let delta = (rgba[i + c] as i32 - want[c] as i32).abs();
            assert!(
                delta <= 1,
                "{what}: channel {c} got {} want {} (Δ{delta})",
                rgba[i + c],
                want[c]
            );
        }
        assert_eq!(rgba[i + 3], 255, "{what}: alpha must be opaque");
    };

    host.render_frame(
        &mut composer,
        &frame_input(
            &canvas,
            &nv,
            ZoomState {
                center_x: 0.25,
                center_y: 0.25,
                scale: 2.0,
            },
        ),
    )
    .expect("compose zoom top-left quadrant");
    expect(
        &host.readback_rgba().expect("readback"),
        [65, 64, 65],
        "zoom 0.25,0.25 → source left half",
    );

    host.render_frame(
        &mut composer,
        &frame_input(
            &canvas,
            &nv,
            ZoomState {
                center_x: 0.75,
                center_y: 0.75,
                scale: 2.0,
            },
        ),
    )
    .expect("compose zoom bottom-right quadrant");
    expect(
        &host.readback_rgba().expect("readback"),
        [193, 192, 193],
        "zoom 0.75,0.75 → source right half",
    );
}
