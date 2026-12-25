//! Golden-image regression for §6.2 passes 3 (cursor/ripple) and 4 (webcam
//! PiP) on the `SurfaceHost` seam, slice 2.
//!
//! Independent truth sources:
//! 1. Colours: same hand-computed f64 chain as `golden_main_screen.rs`
//!    (BT.709 matrix, sRGB↔linear, blends done in linear light before the
//!    sRGB encode). Neutral NV12 (Y=128) card grey = (129,128,129); white
//!    ring at ripple α=0.5 over grey = (205,205,205); α=1 = (255,255,255).
//! 2. PiP geometry + avoidance: `lumen-ir` `PipLayout::corner_rect` and
//!    `solve_webcam_corner` (400 ms dwell hysteresis, 10×focus + 2×subtitle
//!    scoring). Placeholder fill = renderer design constant #26303F.
//! 3. Cursor overlay geometry (disc 6 px, outline to 10 px, ripple 12→60 px,
//!    3 px band) is a renderer design constant; probes pin it against drift.
//!
//! Catches: cursor visibility/style switches leaking, ripple phase/alpha
//! regression, cursor zoom mapping (card-space), PiP corner geometry,
//! avoidance wiring incl. dwell-hysteresis sides.
//! Misses: arrow-shaped cursor & mirror/circular PiP (M4 polish), real
//! camera texture (M1-2/M3), cursor trajectory smoothing (IR domain).

use lumen_ir::{CursorStyle, PipCorner, PipLayout, TimeUs, WEBCAM_DWELL_HYSTERESIS_US};
use lumen_render::{
    CursorOverlay, FrameComposer, FrameInput, Nv12Frame, OffscreenHeadlessHost, SurfaceHost,
    WebcamOverlay, ZoomState,
};

const W: u32 = 1920;
const H: u32 = 1080;
const UV_STRIDE: u32 = 2048; // 960 texels × 2 B = 1920 B → next 256 multiple

fn sample_canvas() -> lumen_ir::Canvas {
    lumen_ir::Canvas {
        width: W,
        height: H,
        fps: 60,
        aspect: "16:9".into(),
        background: lumen_ir::Background {
            kind: lumen_ir::BackgroundKind::Gradient,
            angle_deg: 180,
            stops: vec!["#131b2e".into(), "#090d17".into()],
        },
        padding_ratio: 0.06,
        corner_radius_px: 16.0,
        shadow_intensity: 0.35,
        framing_mode: None,
    }
}

struct SolidNv12 {
    y: Vec<u8>,
    uv: Vec<u8>,
}

fn neutral_nv12() -> SolidNv12 {
    SolidNv12 {
        y: vec![128; (W * H) as usize],
        uv: vec![128; (UV_STRIDE * (H / 2)) as usize],
    }
}

fn frame_input<'a>(
    canvas: &'a lumen_ir::Canvas,
    nv: &'a SolidNv12,
    zoom: ZoomState,
    cursor: Option<CursorOverlay>,
    webcam: Option<WebcamOverlay>,
) -> FrameInput<'a> {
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
        viewport: None,
        cursor,
        webcam,
        camera_video: None,
        camera_matte: None,
        annotations: &[],
        subtitle: None,
    }
}

fn cursor_at(u: f32, v: f32, visible: bool, click_ripple: bool) -> CursorOverlay {
    CursorOverlay {
        u,
        v,
        style: CursorStyle {
            visible,
            smoothing: 0.0,
            size_scale: 1.0,
            click_ripple,
        },
        ripple: None,
    }
}

/// Zoom identity keeps source uv == card uv, so (0.35, 0.30) renders at
/// canvas px (706.6, 349.9) — card origin (0.06, 0.06), card size (0.88, 0.88).
const CX: u32 = 707;
const CY: u32 = 350;

fn probe(rgba: &[u8], x: u32, y: u32) -> [u8; 4] {
    let i = ((y * W + x) * 4) as usize;
    [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
}

fn expect(actual: [u8; 4], want: [u8; 3], what: &str) {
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
}

const GRAY: [u8; 3] = [130, 130, 130];
const RIPPLE_HALF: [u8; 3] = [205, 205, 205];
const WHITE: [u8; 3] = [255, 255, 255];
const BLACK: [u8; 3] = [0, 0, 0];
const PLACEHOLDER: [u8; 3] = [38, 48, 63]; // #26303F

#[test]
fn cursor_overlay_disc_outline_and_style_switches() {
    let canvas = sample_canvas();
    let nv = neutral_nv12();
    let mut composer = FrameComposer::new_headless().expect("headless GPU context");
    let mut host = OffscreenHeadlessHost::new(W, H);

    // Visible cursor: white disc centre, black outline band, grey elsewhere.
    host.render_frame(
        &mut composer,
        &frame_input(
            &canvas,
            &nv,
            ZoomState::default(),
            Some(cursor_at(0.35, 0.30, true, false)),
            None,
        ),
    )
    .expect("compose cursor");
    let rgba = host.readback_rgba().expect("readback");
    expect(probe(&rgba, CX, CY), WHITE, "cursor disc centre");
    expect(probe(&rgba, CX + 8, CY), BLACK, "cursor outline band");
    expect(probe(&rgba, CX + 30, CY), GRAY, "video grey beyond cursor");

    // style.visible = false must suppress the whole overlay.
    host.render_frame(
        &mut composer,
        &frame_input(
            &canvas,
            &nv,
            ZoomState::default(),
            Some(cursor_at(0.35, 0.30, false, false)),
            None,
        ),
    )
    .expect("compose hidden cursor");
    let rgba = host.readback_rgba().expect("readback");
    expect(probe(&rgba, CX, CY), GRAY, "hidden cursor shows video");

    // click_ripple = true + progress 0.5: ring at radius 36 px, white @ α=.5.
    let mut cur = cursor_at(0.35, 0.30, true, true);
    cur.ripple = Some(0.5);
    host.render_frame(
        &mut composer,
        &frame_input(&canvas, &nv, ZoomState::default(), Some(cur), None),
    )
    .expect("compose ripple 0.5");
    let rgba = host.readback_rgba().expect("readback");
    expect(
        probe(&rgba, CX + 36, CY),
        RIPPLE_HALF,
        "ripple ring @36px α=.5",
    );
    expect(probe(&rgba, CX + 90, CY), GRAY, "beyond ripple max radius");
    expect(probe(&rgba, CX, CY), WHITE, "disc stays under ripple");

    // style.click_ripple = false must suppress the ring even with progress set.
    let mut cur = cursor_at(0.35, 0.30, true, false);
    cur.ripple = Some(0.5);
    host.render_frame(
        &mut composer,
        &frame_input(&canvas, &nv, ZoomState::default(), Some(cur), None),
    )
    .expect("compose ripple disabled");
    let rgba = host.readback_rgba().expect("readback");
    expect(
        probe(&rgba, CX + 36, CY),
        GRAY,
        "click_ripple=false suppresses ring",
    );
}

#[test]
fn click_ripple_start_phase_is_full_white_at_r0() {
    let canvas = sample_canvas();
    let nv = neutral_nv12();
    let mut composer = FrameComposer::new_headless().expect("headless GPU context");
    let mut host = OffscreenHeadlessHost::new(W, H);

    let mut cur = cursor_at(0.35, 0.30, true, true);
    cur.ripple = Some(0.0);
    host.render_frame(
        &mut composer,
        &frame_input(&canvas, &nv, ZoomState::default(), Some(cur), None),
    )
    .expect("compose ripple 0.0");
    let rgba = host.readback_rgba().expect("readback");
    expect(
        probe(&rgba, CX + 12, CY),
        WHITE,
        "ripple p=0 full white at r0",
    );
}

#[test]
fn webcam_pip_corner_geometry_and_avoidance() {
    let canvas = sample_canvas();
    let nv = neutral_nv12();
    let mut composer = FrameComposer::new_headless().expect("headless GPU context");
    let mut host = OffscreenHeadlessHost::new(W, H);

    // Layout: 0.25 square, 0.035 margin (IR PipLayout truth), BR corner.
    let layout = PipLayout {
        size: 0.25,
        margin: 0.035,
        subtitle_safe_bottom: 0.8,
    };
    let webcam = |preferred, dwell| {
        Some(WebcamOverlay {
            preferred,
            dwell_us: TimeUs(dwell),
            layout,
            mirror: false,
            circular: false,
            split_top: false,
        })
    };

    // 1.0× whole-frame focus, dwell 0 → hysteresis keeps BottomRight.
    // PipLayout (source screen) mapped onto the card box: BR centre (1534, 863).
    host.render_frame(
        &mut composer,
        &frame_input(
            &canvas,
            &nv,
            ZoomState::default(),
            None,
            webcam(PipCorner::BottomRight, 0),
        ),
    )
    .expect("compose pip br");
    let rgba = host.readback_rgba().expect("readback");
    expect(probe(&rgba, 1534, 863), PLACEHOLDER, "pip br centre");
    expect(probe(&rgba, 500, 500), GRAY, "video grey left of pip");
    expect(
        probe(&rgba, 1743, 979),
        GRAY,
        "pip corner rounding shows video",
    );

    // Focus 1.5× on the BR quadrant + dwell ≥ hysteresis → relocate TopRight.
    let zoom_br = ZoomState {
        center_x: 0.8,
        center_y: 0.8,
        scale: 1.5,
    };
    host.render_frame(
        &mut composer,
        &frame_input(
            &canvas,
            &nv,
            zoom_br,
            None,
            webcam(PipCorner::BottomRight, WEBCAM_DWELL_HYSTERESIS_US),
        ),
    )
    .expect("compose pip relocated");
    let rgba = host.readback_rgba().expect("readback");
    expect(
        probe(&rgba, 1534, 217),
        PLACEHOLDER,
        "pip relocated to top right",
    );
    expect(probe(&rgba, 1534, 863), GRAY, "old br corner back to video");

    // Same obstruction but dwell 0 → hysteresis keeps BottomRight.
    host.render_frame(
        &mut composer,
        &frame_input(
            &canvas,
            &nv,
            zoom_br,
            None,
            webcam(PipCorner::BottomRight, 0),
        ),
    )
    .expect("compose pip hysteresis");
    let rgba = host.readback_rgba().expect("readback");
    expect(
        probe(&rgba, 1534, 863),
        PLACEHOLDER,
        "dwell below hysteresis keeps br",
    );
}
