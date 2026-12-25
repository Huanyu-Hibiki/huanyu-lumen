use lumen_ir::{Background, BackgroundKind, Canvas};
use lumen_render::{
    FrameComposer, FrameInput, OffscreenHeadlessHost, SubtitleOverlay, SurfaceHost, ZoomState,
};

const W: u32 = 1280;
const H: u32 = 720;

fn sample_canvas() -> Canvas {
    Canvas {
        width: W,
        height: H,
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

fn count_diff(a: &[u8], b: &[u8], y_start: u32, y_end: u32) -> usize {
    let mut diff = 0usize;
    for y in y_start..y_end {
        for x in 0..W {
            let i = ((y * W + x) * 4) as usize;
            let max_ch = (0..3)
                .map(|c| (i32::from(a[i + c]) - i32::from(b[i + c])).abs())
                .max()
                .unwrap_or(0);
            if max_ch > 10 {
                diff += 1;
            }
        }
    }
    diff
}

fn count_blue_highlight_x_avg(rgba: &[u8], y_start: u32, y_end: u32) -> (usize, f64) {
    let mut count = 0usize;
    let mut sum_x = 0u64;
    for y in y_start..y_end {
        for x in 0..W {
            let i = ((y * W + x) * 4) as usize;
            let r = i32::from(rgba[i]);
            let b = i32::from(rgba[i + 2]);
            if b > r + 40 {
                count += 1;
                sum_x += u64::from(x);
            }
        }
    }
    let avg = if count > 0 {
        sum_x as f64 / count as f64
    } else {
        0.0
    };
    (count, avg)
}

#[test]
fn renders_bilingual_two_line_subtitle_with_active_word_highlight_deterministically() {
    let canvas = sample_canvas();
    let mut composer = FrameComposer::new_headless().expect("headless GPU");
    let mut host = OffscreenHeadlessHost::new(W, H);

    let plain_input = FrameInput {
        canvas: &canvas,
        video: None,
        zoom: ZoomState::default(),
        viewport: None,
        cursor: None,
        webcam: None,
        camera_video: None,
        camera_matte: None,
        annotations: &[],
        subtitle: None,
    };
    host.render_frame(&mut composer, &plain_input)
        .expect("plain frame");
    let plain = host.readback_rgba().expect("plain readback");

    let sub_w0 = SubtitleOverlay {
        cue_id: "u1".into(),
        text: "点击Deploy按钮部署应用，Then check the build logs".into(),
        words: vec![
            "点击".into(),
            "Deploy".into(),
            "按钮".into(),
            "部署".into(),
            "应用，".into(),
            "Then".into(),
            "check".into(),
            "the".into(),
            "build".into(),
            "logs".into(),
        ],
        active_word_index: Some(0),
    };
    let mut sub_w3 = sub_w0.clone();
    sub_w3.active_word_index = Some(3);

    let input_w0 = FrameInput {
        canvas: &canvas,
        video: None,
        zoom: ZoomState::default(),
        viewport: None,
        cursor: None,
        webcam: None,
        camera_video: None,
        camera_matte: None,
        annotations: &[],
        subtitle: Some(sub_w0),
    };
    host.render_frame(&mut composer, &input_w0)
        .expect("sub w0 first");
    let rgba_w0_a = host.readback_rgba().expect("w0a readback");

    // Second render hits GPU subtitle cache and must match byte-for-byte.
    host.render_frame(&mut composer, &input_w0)
        .expect("sub w0 cached");
    let rgba_w0_b = host.readback_rgba().expect("w0b readback");
    assert_eq!(
        rgba_w0_a, rgba_w0_b,
        "subtitle render must be deterministic"
    );

    let input_w3 = FrameInput {
        canvas: &canvas,
        video: None,
        zoom: ZoomState::default(),
        viewport: None,
        cursor: None,
        webcam: None,
        camera_video: None,
        camera_matte: None,
        annotations: &[],
        subtitle: Some(sub_w3),
    };
    host.render_frame(&mut composer, &input_w3).expect("sub w3");
    let rgba_w3 = host.readback_rgba().expect("w3 readback");

    // Bottom band differs sharply; top half stays completely untouched.
    let bottom_diff = count_diff(&plain, &rgba_w0_a, H / 2, H);
    let top_diff = count_diff(&plain, &rgba_w0_a, 0, H / 2);
    assert!(
        bottom_diff > 2_000,
        "subtitle band must visibly render glyphs + pill (diff={bottom_diff})"
    );
    assert_eq!(
        top_diff, 0,
        "top half must remain untouched by subtitle pass"
    );

    // Active word highlight pill exists and shifts right from word 0 → word 3.
    let (blue0, avg_x0) = count_blue_highlight_x_avg(&rgba_w0_a, H / 2, H);
    let (blue3, avg_x3) = count_blue_highlight_x_avg(&rgba_w3, H / 2, H);
    assert!(
        blue0 > 200,
        "expected blue highlight on word 0, got {blue0}"
    );
    assert!(
        blue3 > 200,
        "expected blue highlight on word 3, got {blue3}"
    );
    assert!(
        avg_x3 > avg_x0 + 40.0,
        "highlight pill should shift right from word 0 ({avg_x0:.1}) to word 3 ({avg_x3:.1})"
    );

    // Long bilingual cue wraps cleanly within 2 lines inside the bottom half.
    let long_sub = SubtitleOverlay {
        cue_id: "u_long".into(),
        text: "欢迎来到 huanyu-lumen 智能录屏剪辑器，这是一段用于验证双行自动换行排版边界的中英文混合长字幕示例".into(),
        words: vec![],
        active_word_index: None,
    };
    let long_input = FrameInput {
        canvas: &canvas,
        video: None,
        zoom: ZoomState::default(),
        viewport: None,
        cursor: None,
        webcam: None,
        camera_video: None,
        camera_matte: None,
        annotations: &[],
        subtitle: Some(long_sub),
    };
    host.render_frame(&mut composer, &long_input)
        .expect("long subtitle");
    let rgba_long = host.readback_rgba().expect("long readback");
    assert_eq!(
        count_diff(&plain, &rgba_long, 0, H / 2),
        0,
        "long subtitle must stay clamped to <= 2 lines in the bottom band"
    );
}
