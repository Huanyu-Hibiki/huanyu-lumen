//! Red test — preview/export parity across target formats (§1 invariant:
//! 预览 ≡ 导出). The live Windows surface reports `Bgra8UnormSrgb`; offscreen
//! export/golden tests use `Rgba8UnormSrgb`. One shader graph must produce
//! identical colours on both, so a frame rendered through two offscreen hosts
//! differing only in target format must match byte-for-byte after the
//! readback normalises both to RGBA8.
//!
//! Catches: pipeline-format regressions (stale single-format pipelines fail
//! validation or drift), readback swizzle bugs.
//! Misses: real swapchain presentation (see `win_preview_host.rs`), GPU
//! differences across adapters (single-machine golden discipline).

use lumen_ir::{Background, BackgroundKind, Canvas};
use lumen_render::{
    FrameComposer, FrameInput, Nv12Frame, OffscreenHeadlessHost, SurfaceHost, ZoomState,
};
use wgpu::TextureFormat;

const W: u32 = 480;
const H: u32 = 270;
const UV_STRIDE: u32 = 512; // 240 texels × 2 B = 480 B → next 256 multiple

#[test]
fn bgra_and_rgba_targets_match_byte_for_byte() {
    let canvas = Canvas {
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
        framing_mode: None,
    };
    // Solid non-neutral chroma so the BT.709 path is exercised too.
    let y = vec![128u8; (W * H) as usize];
    let mut uv = vec![128u8; (UV_STRIDE * (H / 2)) as usize];
    for row in 0..H / 2 {
        for x in 0..W / 2 {
            let i = (row * UV_STRIDE + x * 2) as usize;
            uv[i] = 80;
            uv[i + 1] = 176;
        }
    }
    let input = FrameInput {
        canvas: &canvas,
        video: Some(Nv12Frame {
            width: W,
            height: H,
            y: &y,
            y_stride: W,
            uv: &uv,
            uv_stride: UV_STRIDE,
        }),
        zoom: ZoomState::default(),
        viewport: None,
        cursor: None,
        webcam: None,
        camera_video: None,
        camera_matte: None,
        annotations: &[],
        subtitle: None,
    };

    let mut composer = FrameComposer::new_headless().expect("headless GPU context");
    let mut rgba_host = OffscreenHeadlessHost::new(W, H);
    let mut bgra_host =
        OffscreenHeadlessHost::with_target_format(W, H, TextureFormat::Bgra8UnormSrgb)
            .expect("bgra offscreen host");

    rgba_host
        .render_frame(&mut composer, &input)
        .expect("compose rgba");
    bgra_host
        .render_frame(&mut composer, &input)
        .expect("compose bgra");

    let rgba = rgba_host.readback_rgba().expect("rgba readback");
    let bgra = bgra_host.readback_rgba().expect("bgra readback");
    assert_eq!(
        rgba.len(),
        bgra.len(),
        "same RGBA8 size after normalisation"
    );
    assert_eq!(
        rgba, bgra,
        "BGRA target must match RGBA target after swizzle"
    );
}
