//! Deterministic frame synthesis for the sample's screen and camera tracks.
//!
//! One frame at a time (`render_screen(t_us)`), never a whole clip in memory. Text uses a
//! built-in 5x7 pixel font scaled by an integer factor, so edges are perfectly crisp and
//! no system font is needed. The cursor is deliberately NOT drawn: the product composites
//! it from telemetry (architecture §1 "光标不烧录").

use crate::sample::script::{CANVAS, clicks, page_at, pages};
use lumen_ir::NormRect;

/// An RGB8 frame, 3 bytes per pixel, rows top to bottom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbFrame {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl RgbFrame {
    fn new(width: u32, height: u32, fill: [u8; 3]) -> Self {
        RgbFrame {
            width,
            height,
            pixels: fill
                .iter()
                .copied()
                .cycle()
                .take((width * height * 3) as usize)
                .collect(),
        }
    }

    pub fn px(&self, x: u32, y: u32) -> [u8; 3] {
        let i = ((y * self.width + x) * 3) as usize;
        [self.pixels[i], self.pixels[i + 1], self.pixels[i + 2]]
    }

    fn set(&mut self, x: u32, y: u32, color: [u8; 3]) {
        let i = ((y * self.width + x) * 3) as usize;
        self.pixels[i..i + 3].copy_from_slice(&color);
    }

    /// Paints `color` over the pixel with strength `alpha` in `[0, 1]` (0 leaves it as is).
    fn blend(&mut self, x: u32, y: u32, color: [u8; 3], alpha: f32) {
        let base = self.px(x, y);
        let mixed = std::array::from_fn(|c| {
            (base[c] as f32 + (color[c] as f32 - base[c] as f32) * alpha).round() as u8
        });
        self.set(x, y, mixed);
    }
}

/// Fraction of pixels whose colour differs between two frames of the same size.
pub fn changed_ratio(a: &RgbFrame, b: &RgbFrame) -> f32 {
    assert_eq!(
        (a.width, a.height),
        (b.width, b.height),
        "frames must have the same size"
    );
    let total = (a.width * a.height) as usize;
    if total == 0 {
        return 0.0;
    }
    let changed = a
        .pixels
        .chunks_exact(3)
        .zip(b.pixels.chunks_exact(3))
        .filter(|(p, q)| p != q)
        .count();
    changed as f32 / total as f32
}

// ---- 5x7 pixel font (rows top to bottom, bit 4 = leftmost column) ----------------------

const FONT: [(char, [u8; 7]); 42] = [
    ('0', [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E]),
    ('1', [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E]),
    ('2', [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F]),
    ('3', [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E]),
    ('4', [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02]),
    ('5', [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E]),
    ('6', [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E]),
    ('7', [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08]),
    ('8', [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E]),
    ('9', [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C]),
    ('A', [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11]),
    ('B', [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E]),
    ('C', [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E]),
    ('D', [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C]),
    ('E', [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F]),
    ('F', [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10]),
    ('G', [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F]),
    ('H', [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11]),
    ('I', [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E]),
    ('J', [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C]),
    ('K', [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11]),
    ('L', [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F]),
    ('M', [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11]),
    ('N', [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11]),
    ('O', [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E]),
    ('P', [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10]),
    ('Q', [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D]),
    ('R', [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11]),
    ('S', [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E]),
    ('T', [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04]),
    ('U', [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E]),
    ('V', [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04]),
    ('W', [0x11, 0x11, 0x11, 0x15, 0x15, 0x15, 0x0A]),
    ('X', [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11]),
    ('Y', [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04]),
    ('Z', [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F]),
    (' ', [0, 0, 0, 0, 0, 0, 0]),
    ('.', [0, 0, 0, 0, 0, 0x0C, 0x0C]),
    (':', [0, 0x0C, 0x0C, 0, 0x0C, 0x0C, 0]),
    ('-', [0, 0, 0, 0x1F, 0, 0, 0]),
    (',', [0, 0, 0, 0, 0, 0x0C, 0x04]),
    ('/', [0x01, 0x01, 0x02, 0x04, 0x08, 0x10, 0x10]),
];

fn glyph(c: char) -> [u8; 7] {
    let upper = c.to_ascii_uppercase();
    FONT.iter()
        .find(|(k, _)| *k == upper)
        .map(|(_, rows)| *rows)
        .unwrap_or([0; 7])
}

/// Width and height in pixels of `text` drawn at integer `scale` (5 columns + 1 gap per
/// character, 7 rows, no gap after the last character).
pub fn text_size(text: &str, scale: u32) -> (u32, u32) {
    let chars = text.chars().count() as u32;
    let width = if chars == 0 {
        0
    } else {
        (chars * 6 - 1) * scale
    };
    (width, 7 * scale)
}

fn fill_rect(f: &mut RgbFrame, x: i32, y: i32, w: i32, h: i32, color: [u8; 3]) {
    for yy in y.max(0)..(y + h).min(f.height as i32) {
        for xx in x.max(0)..(x + w).min(f.width as i32) {
            f.set(xx as u32, yy as u32, color);
        }
    }
}

fn draw_text(f: &mut RgbFrame, text: &str, x0: i32, y0: i32, scale: i32, color: [u8; 3]) {
    for (i, c) in text.chars().enumerate() {
        let rows = glyph(c);
        for (r, bits) in rows.iter().enumerate() {
            for col in 0..5 {
                if bits & (1 << (4 - col)) != 0 {
                    let x = x0 + (i as i32 * 6 + col) * scale;
                    let y = y0 + r as i32 * scale;
                    fill_rect(f, x, y, scale, scale, color);
                }
            }
        }
    }
}

/// Rounded rectangle: a rect whose corner pixels farther than `radius` from the corner
/// centres are left untouched.
fn fill_rounded(f: &mut RgbFrame, x: i32, y: i32, w: i32, h: i32, radius: i32, color: [u8; 3]) {
    for yy in y.max(0)..(y + h).min(f.height as i32) {
        for xx in x.max(0)..(x + w).min(f.width as i32) {
            let cx = x + radius + (xx - (x + radius)).max(0).min(w - 2 * radius);
            let cy = y + radius + (yy - (y + radius)).max(0).min(h - 2 * radius);
            if (xx - cx) * (xx - cx) + (yy - cy) * (yy - cy) <= radius * radius {
                f.set(xx as u32, yy as u32, color);
            }
        }
    }
}

fn rect_px(r: NormRect) -> (i32, i32, i32, i32) {
    (
        (r.x * CANVAS.0 as f32).round() as i32,
        (r.y * CANVAS.1 as f32).round() as i32,
        (r.w * CANVAS.0 as f32).round() as i32,
        (r.h * CANVAS.1 as f32).round() as i32,
    )
}

fn tint(base: [u8; 3], amount: i32) -> [u8; 3] {
    base.map(|c| (c as i32 + amount).clamp(0, 255) as u8)
}

const CONTROL_FILL: [u8; 3] = [236, 236, 242];
const CONTROL_LABEL: [u8; 3] = [24, 28, 40];
const ACCENT: [u8; 3] = [255, 196, 0];
const TEXT: [u8; 3] = [245, 247, 250];
const RIPPLE_DURATION_US: i64 = 300_000;

/// The screen at `t_us`: page background, container card, controls, title, timecode,
/// progress bar and click ripples (no cursor).
pub fn render_screen(t_us: i64) -> RgbFrame {
    let page = page_at(t_us)
        .or_else(|| pages().last().cloned())
        .expect("the screenplay has pages");
    let mut f = RgbFrame::new(CANVAS.0, CANVAS.1, page.bg);

    if let Some((_, card)) = page.container {
        let (x, y, w, h) = rect_px(card);
        fill_rounded(&mut f, x, y, w, h, 16, tint(page.bg, 28));
    }
    for (label, _, rect) in &page.controls {
        let (x, y, w, h) = rect_px(*rect);
        fill_rounded(&mut f, x, y, w, h, 12, CONTROL_FILL);
        if !label.is_empty() {
            let (tw, th) = text_size(label, 4);
            draw_text(
                &mut f,
                label,
                x + (w - tw as i32) / 2,
                y + (h - th as i32) / 2,
                4,
                CONTROL_LABEL,
            );
        } else {
            // An unnamed control is drawn as a slider: a track with a knob.
            fill_rect(&mut f, x + 12, y + h / 2 - 3, w - 24, 6, CONTROL_LABEL);
            fill_rect(&mut f, x + w / 3, y + 6, 14, h - 12, CONTROL_LABEL);
        }
    }

    draw_text(&mut f, page.title, 80, 60, 20, TEXT);

    let secs = t_us / 1_000_000;
    let tenths = (t_us % 1_000_000) / 100_000;
    let timecode = format!("T:{:02}.{}", secs, tenths);
    draw_text(&mut f, &timecode, 1500, 700, 12, TEXT);

    // Progress bar: one pixel row of motion per frame, so consecutive frames always differ.
    let progress = (t_us.max(0) as f32 / crate::sample::script::DURATION_US as f32).clamp(0.0, 1.0);
    fill_rect(&mut f, 80, 1000, 1760, 24, tint(page.bg, 20));
    fill_rect(&mut f, 80, 1000, (1760.0 * progress) as i32, 24, ACCENT);

    // Click ripples: a disc growing to 208px, solid for 150ms then fading to nothing.
    for c in clicks() {
        let dt = t_us - c.t_us;
        if !(0..RIPPLE_DURATION_US).contains(&dt) {
            continue;
        }
        let k = dt as f32 / RIPPLE_DURATION_US as f32;
        let (alpha, radius) = if dt < 150_000 {
            (1.0, 8.0 + 200.0 * k)
        } else {
            (
                (RIPPLE_DURATION_US - dt) as f32 / 150_000.0,
                8.0 + 200.0 * k,
            )
        };
        let (cx, cy) = (c.u * CANVAS.0 as f32, c.v * CANVAS.1 as f32);
        let r = radius as i32;
        for yy in (cy as i32 - r).max(0)..(cy as i32 + r).min(f.height as i32) {
            for xx in (cx as i32 - r).max(0)..(cx as i32 + r).min(f.width as i32) {
                let d2 = (xx as f32 - cx).powi(2) + (yy as f32 - cy).powi(2);
                if d2 <= radius * radius {
                    f.blend(xx as u32, yy as u32, ACCENT, alpha);
                }
            }
        }
    }
    f
}

/// A stylised talking-head placeholder on a slowly shifting backdrop.
pub fn render_camera(t_us: i64) -> RgbFrame {
    let mut f = RgbFrame::new(CANVAS.0, CANVAS.1, [0, 0, 0]);
    let shift = (t_us as f32 / 5_000_000.0 * std::f32::consts::TAU).sin() * 18.0;
    for y in 0..CANVAS.1 {
        let v = y as f32 / CANVAS.1 as f32;
        for x in 0..CANVAS.0 {
            let u = x as f32 / CANVAS.0 as f32;
            let color = [
                (44.0 + 30.0 * u + shift).clamp(0.0, 255.0) as u8,
                (62.0 + 20.0 * v + shift).clamp(0.0, 255.0) as u8,
                (96.0 + 40.0 * (1.0 - v) + shift).clamp(0.0, 255.0) as u8,
            ];
            f.set(x, y, color);
        }
    }
    // Shoulders and head; the head bobs by a few pixels to simulate breathing.
    let bob = (t_us as f32 / 2_500_000.0 * std::f32::consts::TAU).sin() * 4.0;
    fill_ellipse(&mut f, 960.0, 1180.0 + bob, 620.0, 520.0, [58, 84, 132]);
    fill_ellipse(&mut f, 960.0, 380.0 + bob, 220.0, 260.0, [232, 188, 158]);
    fill_ellipse(&mut f, 960.0, 300.0 + bob, 224.0, 170.0, [52, 38, 32]);
    f
}

fn fill_ellipse(f: &mut RgbFrame, cx: f32, cy: f32, rx: f32, ry: f32, color: [u8; 3]) {
    let (x0, x1) = ((cx - rx).floor() as i32, (cx + rx).ceil() as i32);
    let (y0, y1) = ((cy - ry).floor() as i32, (cy + ry).ceil() as i32);
    for yy in y0.max(0)..y1.min(f.height as i32) {
        for xx in x0.max(0)..x1.min(f.width as i32) {
            let dx = (xx as f32 - cx) / rx;
            let dy = (yy as f32 - cy) / ry;
            if dx * dx + dy * dy <= 1.0 {
                f.set(xx as u32, yy as u32, color);
            }
        }
    }
}
