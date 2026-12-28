//! Golden tests for real NV12 webcam PiP rendering, mirror flip, alpha matte
//! AI cutout reveal, and preview vs GPU NV12 export parity (`SSIM >= 0.995`).

use lumen_ir::{Background, BackgroundKind, Canvas, PipCorner, PipLayout, TimeUs};
use lumen_render::{
    AlphaMatteFrame, FrameComposer, FrameInput, Nv12Frame, OffscreenHeadlessHost,
    OffscreenNv12Pipeline, SurfaceHost, WebcamOverlay, ZoomState,
};

const W: u32 = 320;
const H: u32 = 180;

fn canvas() -> Canvas {
    Canvas {
        width: W,
        height: H,
        fps: 60,
        aspect: "16:9".into(),
        background: Background {
            kind: BackgroundKind::Gradient,
            angle_deg: 180,
            stops: vec!["#0f172a".into(), "#0f172a".into()],
        },
        padding_ratio: 0.0,
        corner_radius_px: 0.0,
        shadow_intensity: 0.0,
        framing_mode: None,
    }
}

fn split_nv12(width: u32, height: u32, left_y: u8, right_y: u8) -> (Vec<u8>, Vec<u8>) {
    let mut y = vec![right_y; (width * height) as usize];
    for row in 0..height {
        for x in 0..(width / 2) {
            y[(row * width + x) as usize] = left_y;
        }
    }
    let uv = vec![128_u8; (width * (height / 2)) as usize];
    (y, uv)
}

fn px(rgba: &[u8], x: u32, y: u32) -> [u8; 3] {
    let i = ((y * W + x) * 4) as usize;
    [rgba[i], rgba[i + 1], rgba[i + 2]]
}

fn rgba_to_luma(rgba: &[u8]) -> Vec<f32> {
    rgba.chunks_exact(4)
        .map(|p| {
            let (r, g, b) = (
                f32::from(p[0]) / 255.0,
                f32::from(p[1]) / 255.0,
                f32::from(p[2]) / 255.0,
            );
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
        let (dx, dy) = (f64::from(x) - ma, f64::from(y) - mb);
        va += dx * dx;
        vb += dy * dy;
        cov += dx * dy;
    }
    (va, vb, cov) = (va / n, vb / n, cov / n);
    let c1 = (0.01 * 255.0_f64).powi(2);
    let c2 = (0.03 * 255.0_f64).powi(2);
    ((2.0 * ma * mb + c1) * (2.0 * cov + c2)) / ((ma * ma + mb * mb + c1) * (va + vb + c2))
}

#[test]
fn real_webcam_nv12_mirror_matte_cutout_and_export_parity() {
    let c = canvas();
    // Background screen: mid-dark neutral grey (Y = 64).
    let (scr_y, scr_uv) = split_nv12(W, H, 64, 64);
    // Camera: bright left (Y = 220), dark right (Y = 32), 64x64.
    let (cam_y, cam_uv) = split_nv12(64, 64, 220, 32);
    // Matte: left half transparent (0), right half opaque (255).
    let mut matte = vec![255_u8; 64 * 64];
    for row in 0..64 {
        for x in 0..32 {
            matte[row * 64 + x] = 0;
        }
    }
    let layout = PipLayout {
        size: 0.40,
        margin: 0.0,
        subtitle_safe_bottom: 1.0,
    };
    // BottomRight square occupies x in [192..320), y in [108..180) on 320x180.
    // Wait: PipLayout::corner_rect uses size=0.40 in UV -> x:[0.6,1.0], y:[0.6,1.0]
    // -> px x:[192..320), y:[108..180). Left interior sample (212, 144), right (300, 144).

    let mut composer = FrameComposer::new_headless().expect("headless GPU");
    let mut host = OffscreenHeadlessHost::new(W, H);

    // 1. Unmirrored, no matte: left bright, right dark.
    let input_plain = FrameInput {
        canvas: &c,
        video: Some(Nv12Frame {
            width: W,
            height: H,
            y: &scr_y,
            y_stride: W,
            uv: &scr_uv,
            uv_stride: W,
        }),
        zoom: ZoomState::default(),
        viewport: None,
        cursor: None,
        webcam: Some(WebcamOverlay {
            preferred: PipCorner::BottomRight,
            dwell_us: TimeUs(0),
            layout,
            mirror: false,
            circular: false,
            split_top: false,
        }),
        camera_video: Some(Nv12Frame {
            width: 64,
            height: 64,
            y: &cam_y,
            y_stride: 64,
            uv: &cam_uv,
            uv_stride: 64,
        }),
        camera_matte: None,
        annotations: &[],
        subtitle: None,
    };
    host.render_frame(&mut composer, &input_plain)
        .expect("render plain webcam");
    let rgba = host.readback_rgba().expect("readback");
    assert!(
        px(&rgba, 212, 144)[0] > 200,
        "left half bright: {:?}",
        px(&rgba, 212, 144)
    );
    assert!(
        px(&rgba, 300, 144)[0] < 40,
        "right half dark: {:?}",
        px(&rgba, 300, 144)
    );

    // 2. Mirrored: left dark, right bright.
    let input_mirror = FrameInput {
        webcam: Some(WebcamOverlay {
            preferred: PipCorner::BottomRight,
            dwell_us: TimeUs(0),
            layout,
            mirror: true,
            circular: false,
            split_top: false,
        }),
        ..input_plain
    };
    host.render_frame(&mut composer, &input_mirror)
        .expect("render mirrored webcam");
    let rgba_m = host.readback_rgba().expect("readback");
    assert!(
        px(&rgba_m, 212, 144)[0] < 40,
        "mirrored left dark: {:?}",
        px(&rgba_m, 212, 144)
    );
    assert!(
        px(&rgba_m, 300, 144)[0] > 200,
        "mirrored right bright: {:?}",
        px(&rgba_m, 300, 144)
    );

    // 3. With matte cutout (left alpha=0 reveals screen Y=64 ~ RGB 56; right alpha=255 shows cam dark).
    let input_cutout = FrameInput {
        canvas: &c,
        video: Some(Nv12Frame {
            width: W,
            height: H,
            y: &scr_y,
            y_stride: W,
            uv: &scr_uv,
            uv_stride: W,
        }),
        zoom: ZoomState::default(),
        viewport: None,
        cursor: None,
        webcam: Some(WebcamOverlay {
            preferred: PipCorner::BottomRight,
            dwell_us: TimeUs(0),
            layout,
            mirror: false,
            circular: false,
            split_top: false,
        }),
        camera_video: Some(Nv12Frame {
            width: 64,
            height: 64,
            y: &cam_y,
            y_stride: 64,
            uv: &cam_uv,
            uv_stride: 64,
        }),
        camera_matte: Some(AlphaMatteFrame {
            width: 64,
            height: 64,
            alpha: &matte,
        }),
        annotations: &[],
        subtitle: None,
    };
    host.render_frame(&mut composer, &input_cutout)
        .expect("render cutout webcam");
    let rgba_c = host.readback_rgba().expect("readback");
    let left_cut = px(&rgba_c, 212, 144)[0];
    let right_cut = px(&rgba_c, 300, 144)[0];
    assert!(
        (45..=70).contains(&left_cut),
        "matte=0 should reveal screen (~56), got {left_cut}"
    );
    assert!(
        right_cut < 35,
        "matte=255 should show dark camera half, got {right_cut}"
    );

    // 4. Preview vs OffscreenNv12Pipeline export parity (SSIM >= 0.995).
    let mut pipeline = OffscreenNv12Pipeline::<u32>::new(&composer, W, H).expect("nv12 pipeline");
    pipeline
        .submit(&mut composer, &input_cutout, 0)
        .expect("submit");
    let (_, nv12_out) = pipeline
        .drain_next(&composer)
        .expect("drain")
        .expect("frame");
    let exp_y: Vec<f32> = nv12_out[..(W * H) as usize]
        .iter()
        .map(|&b| f32::from(b))
        .collect();
    let score = simple_ssim(&rgba_to_luma(&rgba_c), &exp_y);
    assert!(
        score >= 0.995,
        "cutout preview vs export SSIM {score:.5} < 0.995"
    );
}
