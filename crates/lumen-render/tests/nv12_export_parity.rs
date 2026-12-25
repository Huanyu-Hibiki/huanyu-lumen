//! Contract tests for `OffscreenNv12Pipeline` (M1-4 slice 3): GPU BT.709
//! limited-range NV12 packing + ring-buffered async readback.
//!
//! Independent truth source: a self-contained Rec. ITU-R BT.709-6 reference
//! (`rgba_to_nv12_ref`) applied to the `OffscreenHeadlessHost` RGBA readback
//! (`lumen-render` does not depend on `lumen-media`).
//!
//! Catches: sRGB double-decode (Unorm vs sRGB view), chroma swizzle/offset
//! errors, rounding drift (>1 LSB), staging slot aliasing or FIFO reordering,
//! invalid-dimension guards.
//! Misses: Media Foundation encoder ingestion and MP4 muxing (covered by
//! `export_contract`).

use lumen_ir::{Background, BackgroundKind, Canvas};
use lumen_render::{
    FrameComposer, FrameInput, Nv12Frame, OffscreenHeadlessHost, OffscreenNv12Pipeline,
    RenderError, SurfaceHost, ZoomState,
};

const W: u32 = 1920;
const H: u32 = 1080;

fn sample_canvas(width: u32, height: u32) -> Canvas {
    Canvas {
        width,
        height,
        fps: 60,
        aspect: "16:9".into(),
        background: Background {
            kind: BackgroundKind::Gradient,
            angle_deg: 135,
            stops: vec!["#131b2e".into(), "#090d17".into()],
        },
        padding_ratio: 0.06,
        corner_radius_px: 16.0,
        shadow_intensity: 0.35,
        framing_mode: None,
    }
}

/// Independent Rec. ITU-R BT.709-6 limited-range RGBA8 -> NV12 reference.
fn rgba_to_nv12_ref(rgba: &[u8], width: usize, height: usize) -> Vec<u8> {
    let mut out = vec![0_u8; width * height * 3 / 2];
    let to_byte = |v: f32| v.round().clamp(0.0, 255.0) as u8;
    for i in 0..width * height {
        let r = f32::from(rgba[i * 4]) / 255.0;
        let g = f32::from(rgba[i * 4 + 1]) / 255.0;
        let b = f32::from(rgba[i * 4 + 2]) / 255.0;
        out[i] = to_byte(16.0 + 219.0 * (0.2126 * r + 0.7152 * g + 0.0722 * b));
    }
    let (half_w, half_h) = (width / 2, height / 2);
    for by in 0..half_h {
        for bx in 0..half_w {
            let (mut cb, mut cr) = (0.0_f32, 0.0_f32);
            for dy in 0..2 {
                for dx in 0..2 {
                    let i = ((by * 2 + dy) * width + bx * 2 + dx) * 4;
                    let r = f32::from(rgba[i]) / 255.0;
                    let g = f32::from(rgba[i + 1]) / 255.0;
                    let b = f32::from(rgba[i + 2]) / 255.0;
                    cb += 128.0 + 224.0 * (-0.1146 * r - 0.3854 * g + 0.5 * b);
                    cr += 128.0 + 224.0 * (0.5 * r - 0.4542 * g - 0.0458 * b);
                }
            }
            let o = width * height + (by * half_w + bx) * 2;
            out[o] = to_byte(cb * 0.25);
            out[o + 1] = to_byte(cr * 0.25);
        }
    }
    out
}

fn make_nv12(width: u32, height: u32, y_val: u8, cb: u8, cr: u8) -> (Vec<u8>, Vec<u8>) {
    let y = vec![y_val; (width * height) as usize];
    let mut uv = vec![0_u8; (width * (height / 2)) as usize];
    for px in uv.chunks_exact_mut(2) {
        px[0] = cb;
        px[1] = cr;
    }
    (y, uv)
}

#[test]
fn gpu_nv12_matches_offscreen_rgba_bt709_within_one_lsb() {
    let canvas = sample_canvas(W, H);
    let (y, uv) = make_nv12(W, H, 136, 78, 182);
    let input = FrameInput {
        canvas: &canvas,
        video: Some(Nv12Frame {
            width: W,
            height: H,
            y: &y,
            y_stride: W,
            uv: &uv,
            uv_stride: W,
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

    let mut composer = FrameComposer::new_headless().expect("headless GPU");
    let mut host = OffscreenHeadlessHost::new(W, H);
    host.render_frame(&mut composer, &input)
        .expect("offscreen rgba");
    let rgba = host.readback_rgba().expect("readback rgba");
    let expected = rgba_to_nv12_ref(&rgba, W as usize, H as usize);

    let mut pipeline = OffscreenNv12Pipeline::<u32>::new(&composer, W, H).expect("nv12 pipeline");
    assert!(
        pipeline
            .submit(&mut composer, &input, 0)
            .expect("submit")
            .is_none()
    );
    let (meta, actual) = pipeline
        .drain_next(&composer)
        .expect("drain")
        .expect("one frame");
    assert_eq!(meta, 0);
    assert_eq!(actual.len(), (W as usize * H as usize * 3) / 2);
    assert_eq!(actual.len(), expected.len());

    let mut max_diff = 0_i32;
    let mut sum_diff = 0_u64;
    for (i, (&a, &e)) in actual.iter().zip(expected.iter()).enumerate() {
        let d = (i32::from(a) - i32::from(e)).abs();
        sum_diff += d as u64;
        if d > max_diff {
            max_diff = d;
        }
        assert!(
            d <= 1,
            "byte {i}: gpu={a} ref={e} (diff={d}, plane={})",
            if i < (W * H) as usize { "Y" } else { "UV" }
        );
    }
    let avg_diff = sum_diff as f64 / actual.len() as f64;
    assert!(
        avg_diff < 0.1,
        "average abs diff {avg_diff:.5} must be < 0.1 (max={max_diff})"
    );
}

#[test]
fn ring_pipeline_preserves_fifo_order_across_more_than_ring_depth_frames() {
    const W_SMALL: u32 = 128;
    const H_SMALL: u32 = 72;
    let canvas = sample_canvas(W_SMALL, H_SMALL);
    let mut composer = FrameComposer::new_headless().expect("headless GPU");
    let mut pipeline =
        OffscreenNv12Pipeline::<usize>::new(&composer, W_SMALL, H_SMALL).expect("nv12 pipeline");

    let lumas: [u8; 6] = [32, 64, 96, 128, 160, 192];
    let mut out = Vec::new();
    for (idx, &luma) in lumas.iter().enumerate() {
        let (y, uv) = make_nv12(W_SMALL, H_SMALL, luma, 128, 128);
        let input = FrameInput {
            canvas: &canvas,
            video: Some(Nv12Frame {
                width: W_SMALL,
                height: H_SMALL,
                y: &y,
                y_stride: W_SMALL,
                uv: &uv,
                uv_stride: W_SMALL,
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
        if let Some(frame) = pipeline.submit(&mut composer, &input, idx).expect("submit") {
            out.push(frame);
        }
    }
    while let Some(frame) = pipeline.drain_next(&composer).expect("drain") {
        out.push(frame);
    }

    assert_eq!(out.len(), lumas.len());
    let center = ((H_SMALL / 2) * W_SMALL + (W_SMALL / 2)) as usize;
    let mut prev_luma = 0_u8;
    for (expected_idx, (idx, bytes)) in out.into_iter().enumerate() {
        assert_eq!(idx, expected_idx, "FIFO order violated");
        let y_center = bytes[center];
        assert!(
            y_center > prev_luma,
            "frame {idx} center luma {y_center} must exceed previous {prev_luma}"
        );
        prev_luma = y_center;
    }
}

#[test]
fn rejects_invalid_dimensions() {
    let composer = FrameComposer::new_headless().expect("headless GPU");
    for (w, h) in [(0, 1080), (1920, 0), (1922, 1080), (1920, 1081)] {
        let err = match OffscreenNv12Pipeline::<()>::new(&composer, w, h) {
            Ok(_) => panic!("({w}x{h}) should be rejected"),
            Err(e) => e,
        };
        assert!(
            matches!(err, RenderError::InvalidVideo(_)),
            "({w}x{h}) unexpected error: {err:?}"
        );
    }
}

#[test]
fn limited_range_black_and_white_survive_compose_nv12_roundtrip() {
    let canvas = sample_canvas(W, H);
    let mut composer = FrameComposer::new_headless().expect("headless GPU");
    let mut pipeline = OffscreenNv12Pipeline::<u32>::new(&composer, W, H).expect("nv12 pipeline");
    let center = ((H / 2) * W + (W / 2)) as usize;

    for (want_y, label) in [(16_u8, "black"), (235_u8, "white")] {
        let (y, uv) = make_nv12(W, H, want_y, 128, 128);
        let input = FrameInput {
            canvas: &canvas,
            video: Some(Nv12Frame {
                width: W,
                height: H,
                y: &y,
                y_stride: W,
                uv: &uv,
                uv_stride: W,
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
        pipeline.submit(&mut composer, &input, 0).expect("submit");
        let (_, bytes) = pipeline
            .drain_next(&composer)
            .expect("drain")
            .expect("frame");
        let got_y = bytes[center];
        assert!(
            (i32::from(got_y) - i32::from(want_y)).abs() <= 1,
            "{label}: BT.709 limited luma {want_y} crushed to {got_y}"
        );
    }
}
