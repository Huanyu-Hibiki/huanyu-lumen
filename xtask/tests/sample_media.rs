//! Deterministic frame and audio synthesis (plan M0-3). Truth sources: the screenplay's
//! literal page colours and geometry, the WAV format specification, and hand-picked
//! sample windows (word vs. silence) from the screenplay.

use xtask::sample::audio::{synthesize_mic, wav_bytes};
use xtask::sample::render::{changed_ratio, render_camera, render_screen, text_size};
use xtask::sample::script::CANVAS;

fn px_at(frame: &xtask::sample::render::RgbFrame, u: f32, v: f32) -> [u8; 3] {
    let x = (u * CANVAS.0 as f32) as u32;
    let y = (v * CANVAS.1 as f32) as u32;
    frame.px(x, y)
}

#[test]
fn screen_frames_have_the_canvas_size_and_three_bytes_per_pixel() {
    let f = render_screen(1_000_000);
    assert_eq!((f.width, f.height), (1920, 1080));
    assert_eq!(f.pixels.len(), 1920 * 1080 * 3);
}

#[test]
fn background_follows_the_page_and_switches_exactly_at_8s_and_20s() {
    assert_eq!(
        px_at(&render_screen(7_999_999), 0.5, 0.02),
        [22, 38, 64],
        "Welcome"
    );
    assert_eq!(
        px_at(&render_screen(8_000_000), 0.5, 0.02),
        [64, 28, 48],
        "Deploy"
    );
    assert_eq!(px_at(&render_screen(19_999_999), 0.5, 0.02), [64, 28, 48]);
    assert_eq!(
        px_at(&render_screen(20_000_000), 0.5, 0.02),
        [24, 56, 40],
        "Logs"
    );
}

#[test]
fn a_page_switch_changes_more_than_55_percent_of_pixels_but_a_normal_frame_does_not() {
    let before = render_screen(8_000_000 - 16_667);
    let after = render_screen(8_000_000);
    assert!(
        changed_ratio(&before, &after) > 0.55,
        "page switch must trigger the L3 pixel guard"
    );

    let a = render_screen(5_000_000);
    let b = render_screen(5_016_667);
    let ratio = changed_ratio(&a, &b);
    assert!(ratio > 0.0, "consecutive frames differ: something animates");
    assert!(
        ratio < 0.05,
        "a normal frame must stay far below the page-switch threshold, got {ratio}"
    );
}

#[test]
fn controls_are_drawn_where_the_screenplay_puts_them() {
    let welcome = render_screen(1_000_000);
    // Start button spans u [0.45, 0.55], v [0.55, 0.63]; its fill differs from the background.
    let fill = px_at(&welcome, 0.47, 0.61);
    assert_ne!(fill, [22, 38, 64]);
    // Just outside the button is background again.
    assert_eq!(px_at(&welcome, 0.44, 0.61), [22, 38, 64]);

    // On the Deploy page the Start button is gone and the Deploy button is present.
    let deploy = render_screen(9_000_000);
    assert_eq!(px_at(&deploy, 0.47, 0.61), [64, 28, 48]);
    assert_ne!(px_at(&deploy, 0.70, 0.24), [64, 28, 48]);
    // The Pipeline card container (0.60, 0.10, 0.30, 0.30) tints the background around the button.
    assert_ne!(px_at(&deploy, 0.62, 0.12), [64, 28, 48]);
}

#[test]
fn title_text_is_drawn_in_the_top_left_and_the_timecode_changes_every_second() {
    let f = render_screen(1_000_000);
    let bg = [22, 38, 64];
    let text_pixels = (0..300u32)
        .flat_map(|y| (80..900u32).map(move |x| (x, y)))
        .filter(|(x, y)| f.px(*x, *y) != bg)
        .count();
    assert!(
        text_pixels > 2_000,
        "title glyphs must be visible, found {text_pixels} lit pixels"
    );

    let a = render_screen(1_000_000);
    let b = render_screen(2_000_000);
    let timecode_region = |f: &xtask::sample::render::RgbFrame| {
        (700..800u32)
            .flat_map(|y| (1500..1900u32).map(move |x| (x, y)))
            .map(|(x, y)| f.px(x, y))
            .collect::<Vec<_>>()
    };
    assert_ne!(
        timecode_region(&a),
        timecode_region(&b),
        "timecode must advance"
    );
}

#[test]
fn click_ripples_show_for_300ms_after_a_click() {
    // Click 6 at 17.5s on (0.85, 0.50) lands on bare background; probe 57.6px to its right.
    let probe = |f: &xtask::sample::render::RgbFrame| px_at(f, 0.85 + 0.03, 0.50);
    let bg = [64, 28, 48];
    assert_eq!(
        probe(&render_screen(17_400_000)),
        bg,
        "no ripple before the click"
    );
    assert_ne!(
        probe(&render_screen(17_600_000)),
        bg,
        "ripple visible 100ms after the click"
    );
    assert_eq!(
        probe(&render_screen(17_799_999)),
        bg,
        "ripple faded out by 300ms"
    );
}

#[test]
fn rendering_is_deterministic_and_the_cursor_is_not_baked() {
    assert_eq!(render_screen(5_000_000), render_screen(5_000_000));
    // From 2.62s until 8.5s the screenplay's pointer rests on the Start button (0.50, 0.59).
    // The button interior may contain only its fill and its label colours: a baked cursor
    // would introduce a third colour.
    let f = render_screen(5_000_000);
    let button_rect = lumen_ir::NormRect {
        x: 0.45,
        y: 0.55,
        w: 0.10,
        h: 0.08,
    };
    let x0 = ((button_rect.x + 0.01) * 1920.0) as u32;
    let x1 = ((button_rect.x + button_rect.w - 0.01) * 1920.0) as u32;
    let y0 = ((button_rect.y + 0.01) * 1080.0) as u32;
    let y1 = ((button_rect.y + button_rect.h - 0.01) * 1080.0) as u32;
    let mut colours: std::collections::BTreeSet<[u8; 3]> = Default::default();
    for y in y0..y1 {
        for x in x0..x1 {
            colours.insert(f.px(x, y));
        }
    }
    assert_eq!(
        colours.len(),
        2,
        "only fill + label expected, got {colours:?}"
    );
}

#[test]
fn text_size_follows_the_5x7_font_layout() {
    // 5 columns + 1 column gap per character, 7 rows; no gap after the last character.
    assert_eq!(text_size("WELCOME", 20), (7 * 6 * 20 - 20, 7 * 20));
    assert_eq!(text_size("Deploy", 10), (6 * 60 - 10, 70));
    assert_eq!(text_size("", 10), (0, 70));
}

#[test]
fn camera_placeholder_is_a_portrait_that_moves_slowly() {
    let f = render_camera(1_000_000);
    assert_eq!((f.width, f.height), (1920, 1080));
    assert_eq!(f.pixels.len(), 1920 * 1080 * 3);
    // Head is an ellipse in the upper middle: a pixel on the lower face is skin-toned,
    // the corner is backdrop.
    let head = f.px(960, 520);
    let corner = f.px(10, 10);
    assert_ne!(head, corner);
    assert!(head[0] > head[2], "warm skin tone: red > blue");
    assert_ne!(corner, [0, 0, 0]);
    // The backdrop shifts over time (quarter period apart), so the clip is not a freeze frame.
    assert!(changed_ratio(&render_camera(0), &render_camera(1_250_000)) > 0.01);
    assert_eq!(render_camera(3_000_000), render_camera(3_000_000));
}

// ---- audio ------------------------------------------------------------------------------

#[test]
fn mic_track_is_30s_of_48khz_mono_with_silence_between_lines() {
    let samples = synthesize_mic();
    assert_eq!(samples.len(), 1_440_000, "30s x 48000");
    let peak = samples.iter().map(|s| s.unsigned_abs()).max().unwrap();
    assert!(
        peak > 1_000 && peak <= 32_767,
        "audible but never clipping, peak {peak}"
    );

    let at = |us: i64| samples[us as usize * 48_000 / 1_000_000];
    // Line 1's first word 0.8–1.4s is voiced; the gap 4.0–9.0s is digital silence.
    assert!(
        at(1_000_000) != 0 && at(1_200_000) != 0,
        "word window is voiced"
    );
    for us in [4_000_000i64, 5_000_000, 6_500_000, 8_900_000] {
        assert_eq!(at(us), 0, "silence at {us}us");
    }
    // Deliberate: the 0.05s lead-in of a word ramps up from silence.
    assert_eq!(at(800_000), 0, "envelope starts at zero");
    assert_eq!(synthesize_mic(), samples, "deterministic");
}

#[test]
fn wav_file_matches_the_pcm16_mono_specification() {
    let samples: Vec<i16> = (0..4800).map(|i| (i % 100) as i16 - 50).collect();
    let wav = wav_bytes(&samples, 48_000);
    assert_eq!(wav.len(), 44 + 9_600);
    assert_eq!(&wav[0..4], b"RIFF");
    assert_eq!(
        u32::from_le_bytes(wav[4..8].try_into().unwrap()),
        36 + 9_600
    );
    assert_eq!(&wav[8..12], b"WAVE");
    assert_eq!(&wav[12..16], b"fmt ");
    assert_eq!(u32::from_le_bytes(wav[16..20].try_into().unwrap()), 16);
    assert_eq!(
        u16::from_le_bytes(wav[20..22].try_into().unwrap()),
        1,
        "PCM"
    );
    assert_eq!(
        u16::from_le_bytes(wav[22..24].try_into().unwrap()),
        1,
        "mono"
    );
    assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 48_000);
    assert_eq!(
        u32::from_le_bytes(wav[28..32].try_into().unwrap()),
        96_000,
        "byte rate"
    );
    assert_eq!(
        u16::from_le_bytes(wav[32..34].try_into().unwrap()),
        2,
        "block align"
    );
    assert_eq!(
        u16::from_le_bytes(wav[34..36].try_into().unwrap()),
        16,
        "bits"
    );
    assert_eq!(&wav[36..40], b"data");
    assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()), 9_600);
    assert_eq!(i16::from_le_bytes(wav[44..46].try_into().unwrap()), -50);
    assert_eq!(i16::from_le_bytes(wav[46..48].try_into().unwrap()), -49);
}
