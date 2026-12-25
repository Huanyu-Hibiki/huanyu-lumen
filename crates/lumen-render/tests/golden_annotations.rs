//! Golden tests for §6.2 pass 5 annotations (Blur, Mosaic, Highlight, Arrow)
//! plus preview vs GPU NV12 export parity (`SSIM >= 0.995`).

use lumen_ir::{AnnotationKind, Background, BackgroundKind, Canvas, EvaluatedAnnotation};
use lumen_render::{
    FrameComposer, FrameInput, Nv12Frame, OffscreenHeadlessHost, OffscreenNv12Pipeline,
    SurfaceHost, ZoomState,
};

const W: u32 = 320;
const H: u32 = 180;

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
        padding_ratio: 0.0,
        corner_radius_px: 0.0,
        shadow_intensity: 0.0,
        framing_mode: None,
    }
}

fn checkerboard_nv12() -> (Vec<u8>, Vec<u8>) {
    let mut y = vec![0_u8; (W * H) as usize];
    for row in 0..H {
        for col in 0..W {
            let cell = ((row / 4) + (col / 4)) % 2;
            y[(row * W + col) as usize] = if cell == 0 { 220 } else { 32 };
        }
    }
    let uv = vec![128_u8; (W * (H / 2)) as usize];
    (y, uv)
}

fn region_avg_diff(rgba: &[u8], x0: u32, y0: u32, w: u32, h: u32) -> f64 {
    let mut sum = 0_u64;
    let mut cnt = 0_u64;
    for y in y0..(y0 + h - 4) {
        for x in x0..(x0 + w - 4) {
            let i0 = ((y * W + x) * 4) as usize;
            let i1 = ((y * W + (x + 4)) * 4) as usize;
            sum += (i32::from(rgba[i0]) - i32::from(rgba[i1])).unsigned_abs() as u64;
            cnt += 1;
        }
    }
    sum as f64 / cnt.max(1) as f64
}

fn count_red_pixels(rgba: &[u8], x0: u32, y0: u32, w: u32, h: u32) -> usize {
    let mut hits = 0_usize;
    for y in y0..(y0 + h).min(H) {
        for x in x0..(x0 + w).min(W) {
            let i = ((y * W + x) * 4) as usize;
            if rgba[i] > 180 && rgba[i + 1] < 100 && rgba[i + 2] < 100 {
                hits += 1;
            }
        }
    }
    hits
}

fn count_green_pixels(rgba: &[u8], x0: u32, y0: u32, w: u32, h: u32) -> usize {
    let mut hits = 0_usize;
    for y in y0..(y0 + h).min(H) {
        for x in x0..(x0 + w).min(W) {
            let i = ((y * W + x) * 4) as usize;
            if rgba[i + 1] > 150 && rgba[i + 1] > rgba[i].saturating_add(40) {
                hits += 1;
            }
        }
    }
    hits
}

fn rgba_to_luma(rgba: &[u8]) -> Vec<f32> {
    rgba.chunks_exact(4)
        .map(|px| {
            let r = f32::from(px[0]) / 255.0;
            let g = f32::from(px[1]) / 255.0;
            let b = f32::from(px[2]) / 255.0;
            (16.0 + 219.0 * (0.2126 * r + 0.7152 * g + 0.0722 * b))
                .round()
                .clamp(0.0, 255.0)
        })
        .collect()
}

fn simple_ssim(a: &[f32], b: &[f32]) -> f64 {
    let n = a.len() as f64;
    let ma = a.iter().map(|&v| f64::from(v)).sum::<f64>() / n;
    let mb = b.iter().map(|&v| f64::from(v)).sum::<f64>() / n;
    let (mut va, mut vb, mut cov) = (0.0, 0.0, 0.0);
    for (&x, &y) in a.iter().zip(b.iter()) {
        let dx = f64::from(x) - ma;
        let dy = f64::from(y) - mb;
        va += dx * dx;
        vb += dy * dy;
        cov += dx * dy;
    }
    va /= n;
    vb /= n;
    cov /= n;
    let c1 = (0.01 * 255.0_f64).powi(2);
    let c2 = (0.03 * 255.0_f64).powi(2);
    ((2.0 * ma * mb + c1) * (2.0 * cov + c2)) / ((ma * ma + mb * mb + c1) * (va + vb + c2))
}

#[test]
fn annotation_pass_renders_all_four_kinds_and_matches_nv12_export() {
    let canvas = sample_canvas();
    let (y, uv) = checkerboard_nv12();
    let annotations = vec![
        EvaluatedAnnotation {
            kind: AnnotationKind::Blur,
            rect: [0.05, 0.05, 0.30, 0.35],
            color: "#38bdf8".into(),
            strength: 0.9,
        },
        EvaluatedAnnotation {
            kind: AnnotationKind::Mosaic,
            rect: [0.40, 0.05, 0.30, 0.35],
            color: "#f59e0b".into(),
            strength: 0.9,
        },
        EvaluatedAnnotation {
            kind: AnnotationKind::Highlight,
            rect: [0.05, 0.55, 0.30, 0.35],
            color: "#22c55e".into(),
            strength: 0.8,
        },
        EvaluatedAnnotation {
            kind: AnnotationKind::Arrow,
            rect: [0.45, 0.72, 0.88, 0.72],
            color: "#ef4444".into(),
            strength: 0.8,
        },
    ];

    let mut composer = FrameComposer::new_headless().expect("headless GPU");
    let mut host = OffscreenHeadlessHost::new(W, H);
    let raw_input = FrameInput {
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
    host.render_frame(&mut composer, &raw_input)
        .expect("raw frame");
    let raw_rgba = host.readback_rgba().expect("raw readback");

    let ann_input = FrameInput {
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
        annotations: &annotations,
        subtitle: None,
    };
    host.render_frame(&mut composer, &ann_input)
        .expect("annotated frame");
    let ann_rgba = host.readback_rgba().expect("annotated readback");

    // 1. Blur reduces high-frequency checkerboard contrast dramatically.
    let raw_blur_diff = region_avg_diff(&raw_rgba, 24, 16, 80, 48);
    let out_blur_diff = region_avg_diff(&ann_rgba, 24, 16, 80, 48);
    assert!(
        out_blur_diff < raw_blur_diff * 0.45,
        "blur contrast {out_blur_diff:.2} should drop well below raw {raw_blur_diff:.2}"
    );

    // 2. Mosaic reduces adjacent 4px cell contrast while unannotated corner stays intact.
    let raw_mos_diff = region_avg_diff(&raw_rgba, 136, 16, 80, 48);
    let out_mos_diff = region_avg_diff(&ann_rgba, 136, 16, 80, 48);
    assert!(
        out_mos_diff < raw_mos_diff * 0.55,
        "mosaic contrast {out_mos_diff:.2} should drop well below raw {raw_mos_diff:.2}"
    );
    let unann_raw = region_avg_diff(&raw_rgba, 248, 16, 56, 48);
    let unann_out = region_avg_diff(&ann_rgba, 248, 16, 56, 48);
    assert!(
        (unann_raw - unann_out).abs() < 1.0,
        "unannotated region changed: raw={unann_raw:.2} out={unann_out:.2}"
    );

    // 3. Highlight draws green border/tint pixels inside its box.
    assert!(
        count_green_pixels(&ann_rgba, 16, 99, 96, 63) > 400,
        "expected green highlight pixels"
    );

    // 4. Arrow draws red pixels at midpoint and near tip.
    assert!(
        count_red_pixels(&ann_rgba, 195, 118, 40, 24) > 20,
        "expected red arrow shaft near midpoint"
    );
    assert!(
        count_red_pixels(&ann_rgba, 255, 112, 30, 36) > 30,
        "expected red arrowhead near tip"
    );

    // 5. Preview RGBA->NV12 luma matches GPU OffscreenNv12Pipeline export luma (SSIM >= 0.995).
    let mut pipeline = OffscreenNv12Pipeline::<u32>::new(&composer, W, H).expect("nv12 pipeline");
    pipeline
        .submit(&mut composer, &ann_input, 0)
        .expect("submit");
    let (_, nv12_bytes) = pipeline
        .drain_next(&composer)
        .expect("drain")
        .expect("frame");
    let exp_y: Vec<f32> = nv12_bytes[..(W * H) as usize]
        .iter()
        .map(|&b| f32::from(b))
        .collect();
    let prev_y = rgba_to_luma(&ann_rgba);
    let score = simple_ssim(&prev_y, &exp_y);
    assert!(score >= 0.995, "preview vs export SSIM {score:.5} < 0.995");
}
