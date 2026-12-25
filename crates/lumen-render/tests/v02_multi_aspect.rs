//! Integration tests for v0.2 slice V2-3: multi-aspect `FrameComposer`
//! rendering (`16:9` unchanged, `9:16` `SmartCrop` / `FitCard` / `split_top` /
//! portrait-safe subtitles, `1:1` `SmartCrop`).

use lumen_ir::{Background, BackgroundKind, Canvas, FramingMode, PipCorner, PipLayout, TimeUs};
use lumen_render::{
    FrameComposer, FrameInput, Nv12Frame, OffscreenHeadlessHost, SubtitleOverlay, SurfaceHost,
    ViewportCrop, WebcamOverlay, ZoomState,
};

fn make_canvas(w: u32, h: u32, aspect: &str, pad: f32, framing: Option<FramingMode>) -> Canvas {
    Canvas {
        width: w,
        height: h,
        fps: 60,
        aspect: aspect.into(),
        background: Background {
            kind: BackgroundKind::Gradient,
            angle_deg: 180,
            stops: vec!["#131b2e".into(), "#090d17".into()],
        },
        padding_ratio: pad,
        corner_radius_px: 16.0,
        shadow_intensity: 0.35,
        framing_mode: framing,
    }
}

fn solid_nv12(w: u32, h: u32, y_val: u8, cb: u8, cr: u8) -> (Vec<u8>, Vec<u8>) {
    let y = vec![y_val; (w * h) as usize];
    let mut uv = vec![0_u8; (w * (h / 2)) as usize];
    for p in uv.chunks_exact_mut(2) {
        p[0] = cb;
        p[1] = cr;
    }
    (y, uv)
}

fn four_stripe_nv12(w: u32, h: u32) -> (Vec<u8>, Vec<u8>) {
    let lumas = [40_u8, 100, 165, 225];
    let mut y = vec![0_u8; (w * h) as usize];
    for row in 0..h {
        for x in 0..w {
            y[(row * w + x) as usize] = lumas[((x * 4) / w).min(3) as usize];
        }
    }
    (y, vec![128_u8; (w * (h / 2)) as usize])
}

fn nv12(w: u32, h: u32, data: &(Vec<u8>, Vec<u8>)) -> Nv12Frame<'_> {
    Nv12Frame {
        width: w,
        height: h,
        y: &data.0,
        y_stride: w,
        uv: &data.1,
        uv_stride: w,
    }
}

#[allow(clippy::too_many_arguments)]
fn render(
    composer: &mut FrameComposer,
    host: &mut OffscreenHeadlessHost,
    canvas: &Canvas,
    video: Option<Nv12Frame<'_>>,
    viewport: Option<ViewportCrop>,
    webcam: Option<WebcamOverlay>,
    camera_video: Option<Nv12Frame<'_>>,
    subtitle: Option<SubtitleOverlay>,
) -> Vec<u8> {
    let input = FrameInput {
        canvas,
        video,
        zoom: ZoomState::default(),
        viewport,
        cursor: None,
        webcam,
        camera_video,
        camera_matte: None,
        annotations: &[],
        subtitle,
    };
    host.render_frame(composer, &input).expect("render frame");
    host.readback_rgba().expect("readback")
}

fn px(rgba: &[u8], w: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * w + x) * 4) as usize;
    [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
}

fn expect_rgb(actual: [u8; 4], want: [u8; 3], tol: i32, what: &str) {
    for c in 0..3 {
        let d = (i32::from(actual[c]) - i32::from(want[c])).abs();
        assert!(
            d <= tol,
            "{what}: ch {c} got {:?} want {want:?}",
            &actual[..3]
        );
    }
    assert_eq!(actual[3], 255, "{what}: alpha must be opaque");
}

#[test]
fn landscape_16_9_fit_card_remains_unchanged() {
    let (w, h) = (640_u32, 360_u32);
    let canvas = make_canvas(w, h, "16:9", 0.06, None);
    let vid = solid_nv12(w, h, 128, 80, 176); // BT.709 -> [216, 115, 29]
    let mut composer = FrameComposer::new_headless().expect("headless GPU");
    let mut host = OffscreenHeadlessHost::new(w, h);
    let rgba = render(
        &mut composer,
        &mut host,
        &canvas,
        Some(nv12(w, h, &vid)),
        None,
        None,
        None,
        None,
    );
    expect_rgb(px(&rgba, w, 320, 180), [216, 115, 29], 2, "16:9 centre");
    expect_rgb(px(&rgba, w, 320, 8), [19, 27, 46], 2, "16:9 top bg");
    expect_rgb(px(&rgba, w, 320, 352), [9, 13, 24], 2, "16:9 bottom bg");
}

#[test]
fn portrait_9_16_smart_crop_fills_without_stretch_and_pans() {
    let (cw, ch, vw, vh) = (540_u32, 960_u32, 640_u32, 360_u32);
    let canvas = make_canvas(cw, ch, "9:16", 0.04, Some(FramingMode::SmartCrop));
    let vid = four_stripe_nv12(vw, vh);
    let mut composer = FrameComposer::new_headless().expect("headless GPU");
    let mut host = OffscreenHeadlessHost::new(cw, ch);
    let sx = (vw as f32 / vh as f32) / (cw as f32 / ch as f32);

    let center = render(
        &mut composer,
        &mut host,
        &canvas,
        Some(nv12(vw, vh, &vid)),
        Some(ViewportCrop::clamp_bounds(0.5, 0.5, sx, 1.0)),
        None,
        None,
        None,
    );
    let (l, r) = (px(&center, cw, 71, 480)[0], px(&center, cw, 469, 480)[0]);
    assert!(
        (80..=118).contains(&l) && (155..=192).contains(&r),
        "SmartCrop cover failed: left={l} right={r}"
    );
    assert!(px(&center, cw, 71, 80)[0] > 75 && px(&center, cw, 469, 880)[0] > 145);
    expect_rgb(px(&center, cw, 270, 8), [19, 27, 46], 2, "top padding bg");

    let lp = render(
        &mut composer,
        &mut host,
        &canvas,
        Some(nv12(vw, vh, &vid)),
        Some(ViewportCrop::clamp_bounds(0.16, 0.5, sx, 1.0)),
        None,
        None,
        None,
    );
    let rp = render(
        &mut composer,
        &mut host,
        &canvas,
        Some(nv12(vw, vh, &vid)),
        Some(ViewportCrop::clamp_bounds(0.84, 0.5, sx, 1.0)),
        None,
        None,
        None,
    );
    assert!(px(&lp, cw, 270, 480)[0] < 55 && px(&rp, cw, 270, 480)[0] > 220);
}

#[test]
fn portrait_9_16_fit_card_leaves_background_bars() {
    let (cw, ch, vw, vh) = (540_u32, 960_u32, 640_u32, 360_u32);
    let canvas = make_canvas(cw, ch, "9:16", 0.06, Some(FramingMode::FitCard));
    let vid = solid_nv12(vw, vh, 128, 80, 176);
    let mut composer = FrameComposer::new_headless().expect("headless GPU");
    let mut host = OffscreenHeadlessHost::new(cw, ch);
    let rgba = render(
        &mut composer,
        &mut host,
        &canvas,
        Some(nv12(vw, vh, &vid)),
        None,
        None,
        None,
        None,
    );
    expect_rgb(px(&rgba, cw, 270, 480), [216, 115, 29], 2, "FitCard centre");
    let (top, bot) = (px(&rgba, cw, 270, 200), px(&rgba, cw, 270, 760));
    assert!(
        top[2] > top[0] && bot[2] > bot[0],
        "expected bg bars: top={top:?} bot={bot:?}"
    );
}

#[test]
fn portrait_9_16_subtitle_respects_15_percent_bottom_safe_zone_and_cache_invalidates() {
    let (cw, ch) = (540_u32, 960_u32);
    let portrait = make_canvas(cw, ch, "9:16", 0.0, None);
    let landscape = make_canvas(cw, ch, "16:9", 0.0, None);
    let mut composer = FrameComposer::new_headless().expect("headless GPU");
    let mut host = OffscreenHeadlessHost::new(cw, ch);
    let plain = render(
        &mut composer,
        &mut host,
        &portrait,
        None,
        None,
        None,
        None,
        None,
    );
    let sub = SubtitleOverlay {
        cue_id: "c_port".into(),
        text: "竖屏安全区字幕测试，确保底部留出百分之十五的安全边距不被遮挡".into(),
        words: vec![],
        active_word_index: None,
    };
    let _ = render(
        &mut composer,
        &mut host,
        &landscape,
        None,
        None,
        None,
        None,
        Some(sub.clone()),
    );
    let rgba = render(
        &mut composer,
        &mut host,
        &portrait,
        None,
        None,
        None,
        None,
        Some(sub),
    );
    let (mut diff_count, mut bottom_y) = (0_usize, 0_u32);
    for y in 0..ch {
        for x in 0..cw {
            let (a, b) = (px(&plain, cw, x, y), px(&rgba, cw, x, y));
            if (0..3).any(|c| (i32::from(a[c]) - i32::from(b[c])).abs() > 10) {
                diff_count += 1;
                bottom_y = bottom_y.max(y);
            }
        }
    }
    let limit = (ch as f32 * 0.85) as u32 + 2;
    assert!(
        diff_count > 1_000 && bottom_y <= limit,
        "diff={diff_count} bottom_y={bottom_y} limit={limit}"
    );
}

#[test]
fn square_1_1_smart_crop_fills_without_stretch() {
    let (cw, ch, vw, vh) = (540_u32, 540_u32, 640_u32, 360_u32);
    let canvas = make_canvas(cw, ch, "1:1", 0.05, None);
    let vid = four_stripe_nv12(vw, vh);
    let mut composer = FrameComposer::new_headless().expect("headless GPU");
    let mut host = OffscreenHeadlessHost::new(cw, ch);
    let rgba = render(
        &mut composer,
        &mut host,
        &canvas,
        Some(nv12(vw, vh, &vid)),
        None,
        None,
        None,
        None,
    );
    let (card_x, card_w) = ((0.05 * cw as f32) as u32, (0.90 * cw as f32) as u32);
    let (lx, rx) = (
        card_x + (card_w as f32 * 0.15) as u32,
        card_x + (card_w as f32 * 0.85) as u32,
    );
    let (l, r) = (px(&rgba, cw, lx, 270)[0], px(&rgba, cw, rx, 270)[0]);
    assert!(
        (80..=118).contains(&l) && (155..=192).contains(&r),
        "1:1 cover failed: left={l} right={r}"
    );
    assert!(px(&rgba, cw, lx, 60)[0] > 75);
    expect_rgb(px(&rgba, cw, 270, 5), [19, 27, 46], 2, "1:1 top padding bg");
}

#[test]
fn portrait_9_16_split_top_places_webcam_above_and_screen_below() {
    let (cw, ch, vw, vh) = (540_u32, 960_u32, 640_u32, 360_u32);
    let canvas = make_canvas(cw, ch, "9:16", 0.0, Some(FramingMode::SmartCrop));
    let scr = solid_nv12(vw, vh, 128, 80, 176); // orange
    let cam = solid_nv12(vw, vh, 128, 184, 88); // blue
    let split_cam = |circular| {
        Some(WebcamOverlay {
            preferred: PipCorner::TopLeft,
            dwell_us: TimeUs(0),
            layout: PipLayout {
                size: 1.0,
                margin: 0.0,
                subtitle_safe_bottom: 1.0,
            },
            mirror: false,
            circular,
            split_top: true,
        })
    };
    let mut composer = FrameComposer::new_headless().expect("headless GPU");
    let mut host = OffscreenHeadlessHost::new(cw, ch);
    let rgba = render(
        &mut composer,
        &mut host,
        &canvas,
        Some(nv12(vw, vh, &scr)),
        None,
        split_cam(true),
        Some(nv12(vw, vh, &cam)),
        None,
    );
    let split_y = (ch as f32 * 0.35) as u32;
    for &(x, y) in &[(270, split_y / 2), (10, 10), (cw - 10, split_y - 10)] {
        let p = px(&rgba, cw, x, y);
        assert!(
            p[2] > p[0].saturating_add(80),
            "top 35% ({x},{y}) expected blue, got {p:?}"
        );
    }
    for &(x, y) in &[(270, split_y + 200), (10, split_y + 10), (cw - 10, ch - 10)] {
        let p = px(&rgba, cw, x, y);
        assert!(
            p[0] > p[2].saturating_add(80),
            "bottom 65% ({x},{y}) expected orange, got {p:?}"
        );
    }

    let wide = four_stripe_nv12(800, 200);
    let cover = render(
        &mut composer,
        &mut host,
        &canvas,
        Some(nv12(vw, vh, &scr)),
        None,
        split_cam(false),
        Some(nv12(800, 200, &wide)),
        None,
    );
    let (cl, cr) = (
        px(&cover, cw, 16, split_y / 2)[0],
        px(&cover, cw, cw - 16, split_y / 2)[0],
    );
    assert!(
        (80..=118).contains(&cl) && (155..=192).contains(&cr),
        "split_top camera cover failed: left={cl} right={cr}"
    );
}

#[test]
fn portrait_9_16_split_top_without_camera_frame_degrades_to_full_screen() {
    let (cw, ch, vw, vh) = (540_u32, 960_u32, 640_u32, 360_u32);
    let canvas = make_canvas(cw, ch, "9:16", 0.0, Some(FramingMode::SmartCrop));
    let scr = solid_nv12(vw, vh, 128, 80, 176); // BT.709 -> [216, 115, 29]
    let webcam = Some(WebcamOverlay {
        preferred: PipCorner::TopLeft,
        dwell_us: TimeUs(0),
        layout: PipLayout {
            size: 1.0,
            margin: 0.0,
            subtitle_safe_bottom: 1.0,
        },
        mirror: false,
        circular: false,
        split_top: true,
    });
    let mut composer = FrameComposer::new_headless().expect("headless GPU");
    let mut host = OffscreenHeadlessHost::new(cw, ch);
    let rgba = render(
        &mut composer,
        &mut host,
        &canvas,
        Some(nv12(vw, vh, &scr)),
        None,
        webcam,
        None,
        None,
    );
    // Must render full main screen (orange) across top 35% instead of grey-blue placeholder bar.
    for &(x, y) in &[(270, 80), (16, 16), (cw - 16, 200), (270, 700)] {
        expect_rgb(px(&rgba, cw, x, y), [216, 115, 29], 2, "split_top fallback");
    }
}
