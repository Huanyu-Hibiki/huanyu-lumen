//! Deterministic CPU subtitle rasterizer powered by `cosmic-text` (MIT) and
//! bundled Noto Sans CJK SC (OFL-1.1) — ADR-0007.
//!
//! Only the bundled font is loaded into `fontdb::Database` so Windows and macOS
//! produce identical line breaks, glyph metrics, and highlight pills.

use cosmic_text::{
    Align, Attrs, Buffer, Family, FontSystem, Metrics, Shaping, SwashCache, SwashContent, Wrap,
    fontdb,
};

use crate::SubtitleOverlay;

const NOTO_SANS_SC_MEDIUM: &[u8] = include_bytes!("../../../assets/fonts/NotoSansSC-Medium.otf");

/// Premultiplied-composited subtitle band converted to unpremultiplied sRGB RGBA8.
pub(crate) struct RasterizedSubtitle {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) rect_uv: [f32; 4],
    pub(crate) rgba: Vec<u8>,
}

pub(crate) struct SubtitleRasterizer {
    font_system: FontSystem,
    swash_cache: SwashCache,
    family_name: String,
}

struct GlyphDraw {
    x: i32,
    y: i32,
    cache_key: cosmic_text::CacheKey,
}

struct LineSpec {
    glyphs: Vec<GlyphDraw>,
    hl_bounds: Option<(f32, f32)>,
}

impl SubtitleRasterizer {
    pub(crate) fn new() -> Self {
        let mut db = fontdb::Database::new();
        db.load_font_source(fontdb::Source::Binary(std::sync::Arc::new(
            NOTO_SANS_SC_MEDIUM,
        )));
        let family_name = db
            .faces()
            .next()
            .and_then(|face| face.families.first())
            .map(|(name, _)| name.clone())
            .unwrap_or_else(|| "Noto Sans SC".to_owned());
        let font_system = FontSystem::new_with_locale_and_db("zh-CN".to_owned(), db);
        Self {
            font_system,
            swash_cache: SwashCache::new(),
            family_name,
        }
    }

    /// Rasterizes up to 2 bottom-centered lines with a dark rounded pill,
    /// active spoken word highlight pill, black outline, and white glyphs.
    pub(crate) fn rasterize(
        &mut self,
        sub: &SubtitleOverlay,
        frame_w: u32,
        frame_h: u32,
    ) -> Option<RasterizedSubtitle> {
        if frame_w == 0 || frame_h == 0 {
            return None;
        }
        if frame_w < 2 || frame_h < 2 {
            return None;
        }
        let (display_text, hl_range) = build_display_and_highlight(sub);
        if display_text.trim().is_empty() {
            return None;
        }

        let font_size = (frame_h as f32 * 0.040).clamp(16.0, 56.0);
        let line_height = (font_size * 1.35).round();
        let max_w = (frame_w as f32 * 0.80).max(64.0);
        let pad_x = (font_size * 0.65).round();
        let pad_y = (font_size * 0.35).round();

        let mut buffer = Buffer::new(&mut self.font_system, Metrics::new(font_size, line_height));
        buffer.set_wrap(&mut self.font_system, Wrap::WordOrGlyph);
        buffer.set_size(&mut self.font_system, Some(max_w), None);
        let attrs = Attrs::new().family(Family::Name(&self.family_name));
        buffer.set_text(
            &mut self.font_system,
            &display_text,
            &attrs,
            Shaping::Advanced,
            Some(Align::Center),
        );
        buffer.shape_until_scroll(&mut self.font_system, false);

        let all_runs: Vec<_> = buffer.layout_runs().collect();
        if all_runs.is_empty() {
            return None;
        }

        // Keep at most 2 lines; if longer, window around the line holding the active word.
        let active_run = hl_range.and_then(|(hs, he)| {
            all_runs
                .iter()
                .position(|run| run.glyphs.iter().any(|g| g.start < he && g.end > hs))
        });
        let start_idx = if all_runs.len() <= 2 {
            0
        } else {
            active_run
                .unwrap_or(0)
                .saturating_sub(1)
                .min(all_runs.len() - 2)
        };
        let selected = &all_runs[start_idx..(start_idx + 2).min(all_runs.len())];

        let mut min_x = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut lines = Vec::with_capacity(selected.len());
        for run in selected {
            let line_y = pad_y + (run.line_y - selected[0].line_top);
            let mut glyphs = Vec::with_capacity(run.glyphs.len());
            let mut hl_min = f32::INFINITY;
            let mut hl_max = f32::NEG_INFINITY;
            for g in run.glyphs {
                let gx0 = g.x;
                let gx1 = g.x + g.w;
                min_x = min_x.min(gx0);
                max_x = max_x.max(gx1);
                if let Some((hs, he)) = hl_range
                    && g.start < he
                    && g.end > hs
                {
                    hl_min = hl_min.min(gx0);
                    hl_max = hl_max.max(gx1);
                }
                let phys = g.physical((0.0, line_y), 1.0);
                glyphs.push(GlyphDraw {
                    x: phys.x,
                    y: phys.y,
                    cache_key: phys.cache_key,
                });
            }
            let hl_bounds = if hl_min < hl_max {
                Some((hl_min, hl_max))
            } else {
                None
            };
            lines.push(LineSpec { glyphs, hl_bounds });
        }
        if !min_x.is_finite() || !max_x.is_finite() {
            return None;
        }

        let content_w = (max_x - min_x).max(font_size);
        let band_w = ((content_w + pad_x * 2.0 + 4.0).ceil() as u32)
            .min(frame_w)
            .max(2);
        let band_w = (band_w & !1).max(2);
        let content_h = selected.len() as f32 * line_height;
        let band_h = ((content_h + pad_y * 2.0 + 4.0).ceil() as u32)
            .min(frame_h)
            .max(2);
        let band_h = (band_h & !1).max(2);

        let origin_x = pad_x + 2.0 - min_x;
        let mut canvas = vec![[0.0_f32; 4]; (band_w * band_h) as usize];

        // 1. Rounded semi-transparent dark backdrop pill (#0B101D, α=0.78).
        draw_rounded_rect(
            &mut canvas,
            band_w,
            band_h,
            [0.0, 0.0, band_w as f32, band_h as f32],
            12.0,
            [11.0 / 255.0, 16.0 / 255.0, 29.0 / 255.0, 0.78],
        );

        // 2. Active spoken word highlight pill (#2563EB, α=0.94).
        for (row_idx, line) in lines.iter().enumerate() {
            if let Some((hx0, hx1)) = line.hl_bounds {
                let top = pad_y + row_idx as f32 * line_height + 1.0;
                draw_rounded_rect(
                    &mut canvas,
                    band_w,
                    band_h,
                    [
                        origin_x + hx0 - 4.0,
                        top,
                        (hx1 - hx0) + 8.0,
                        (line_height - 2.0).max(4.0),
                    ],
                    6.0,
                    [37.0 / 255.0, 99.0 / 255.0, 235.0 / 255.0, 0.94],
                );
            }
        }

        // 3. Glyph outline pass (4-way ±1 px black), then crisp white foreground pass.
        let ox = origin_x.round() as i32;
        for pass in 0..2 {
            let color = if pass == 0 {
                [0.0, 0.0, 0.0, 0.85]
            } else {
                [1.0, 1.0, 1.0, 1.0]
            };
            let offsets: &[(i32, i32)] = if pass == 0 {
                &[(-1, 0), (1, 0), (0, -1), (0, 1)]
            } else {
                &[(0, 0)]
            };
            for line in &lines {
                for g in &line.glyphs {
                    let Some(image) = self
                        .swash_cache
                        .get_image(&mut self.font_system, g.cache_key)
                    else {
                        continue;
                    };
                    if image.content != SwashContent::Mask {
                        continue;
                    }
                    let base_x = ox + g.x + image.placement.left;
                    let base_y = g.y - image.placement.top;
                    let iw = image.placement.width as usize;
                    let ih = image.placement.height as usize;
                    for &(dx, dy) in offsets {
                        for py in 0..ih {
                            let ty = base_y + dy + py as i32;
                            if ty < 0 || ty >= band_h as i32 {
                                continue;
                            }
                            for px in 0..iw {
                                let tx = base_x + dx + px as i32;
                                if tx < 0 || tx >= band_w as i32 {
                                    continue;
                                }
                                let cov = f32::from(image.data[py * iw + px]) / 255.0;
                                if cov > 0.0 {
                                    let idx = ty as usize * band_w as usize + tx as usize;
                                    blend_premul(&mut canvas[idx], color, cov);
                                }
                            }
                        }
                    }
                }
            }
        }

        // Convert premultiplied float RGBA → unpremultiplied sRGB u8 RGBA for Rgba8UnormSrgb upload.
        let mut rgba = Vec::with_capacity(canvas.len() * 4);
        for px in canvas {
            let a = px[3].clamp(0.0, 1.0);
            let (r, g, b) = if a > 1e-5 {
                (px[0] / a, px[1] / a, px[2] / a)
            } else {
                (0.0, 0.0, 0.0)
            };
            rgba.push((r.clamp(0.0, 1.0) * 255.0).round() as u8);
            rgba.push((g.clamp(0.0, 1.0) * 255.0).round() as u8);
            rgba.push((b.clamp(0.0, 1.0) * 255.0).round() as u8);
            rgba.push((a * 255.0).round() as u8);
        }

        let pos_x = (frame_w.saturating_sub(band_w) / 2) as f32;
        let bottom_margin = (frame_h as f32 * 0.055).round();
        let pos_y = (frame_h as f32 - bottom_margin - band_h as f32).max(0.0);
        Some(RasterizedSubtitle {
            width: band_w,
            height: band_h,
            rect_uv: [
                pos_x / frame_w as f32,
                pos_y / frame_h as f32,
                band_w as f32 / frame_w as f32,
                band_h as f32 / frame_h as f32,
            ],
            rgba,
        })
    }
}

fn build_display_and_highlight(sub: &SubtitleOverlay) -> (String, Option<(usize, usize)>) {
    if sub.words.is_empty() {
        return (sub.text.clone(), None);
    }
    let mut out = String::new();
    let mut hl = None;
    for (i, word) in sub.words.iter().enumerate() {
        if i > 0 {
            let prev_latin = sub.words[i - 1]
                .chars()
                .last()
                .is_some_and(|c| c.is_ascii_alphanumeric());
            let next_latin = word
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric());
            if prev_latin && next_latin {
                out.push(' ');
            }
        }
        let start = out.len();
        out.push_str(word);
        let end = out.len();
        if sub.active_word_index == Some(i) {
            hl = Some((start, end));
        }
    }
    if !sub.text.is_empty() && out != sub.text {
        return (sub.text.clone(), None);
    }
    (out, hl)
}

fn blend_premul(dst: &mut [f32; 4], src_srgb: [f32; 4], coverage: f32) {
    let sa = (src_srgb[3] * coverage).clamp(0.0, 1.0);
    let inv = 1.0 - sa;
    dst[0] = src_srgb[0] * sa + dst[0] * inv;
    dst[1] = src_srgb[1] * sa + dst[1] * inv;
    dst[2] = src_srgb[2] * sa + dst[2] * inv;
    dst[3] = sa + dst[3] * inv;
}

fn draw_rounded_rect(
    canvas: &mut [[f32; 4]],
    cw: u32,
    ch: u32,
    rect: [f32; 4],
    radius: f32,
    color: [f32; 4],
) {
    let [rx, ry, rw, rh] = rect;
    let x0 = (rx.floor() as i32 - 1).max(0) as u32;
    let y0 = (ry.floor() as i32 - 1).max(0) as u32;
    let x1 = ((rx + rw).ceil() as i32 + 1).min(cw as i32).max(0) as u32;
    let y1 = ((ry + rh).ceil() as i32 + 1).min(ch as i32).max(0) as u32;
    let hw = rw * 0.5;
    let hh = rh * 0.5;
    let r = radius.min(hw).min(hh).max(0.0);
    let cx = rx + hw;
    let cy = ry + hh;
    for y in y0..y1 {
        let py = y as f32 + 0.5;
        for x in x0..x1 {
            let px = x as f32 + 0.5;
            let qx = (px - cx).abs() - (hw - r);
            let qy = (py - cy).abs() - (hh - r);
            let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
            let inside = qx.max(qy).min(0.0);
            let sdf = outside + inside - r;
            let cov = (0.5 - sdf).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_premul(
                    &mut canvas[y as usize * cw as usize + x as usize],
                    color,
                    cov,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rasterize_returns_none_for_degenerate_1px_frame() {
        let mut r = SubtitleRasterizer::new();
        let sub = SubtitleOverlay {
            cue_id: "c1".into(),
            text: "Hi".into(),
            words: vec!["Hi".into()],
            active_word_index: Some(0),
        };
        assert!(r.rasterize(&sub, 1, 1080).is_none());
        assert!(r.rasterize(&sub, 1920, 1).is_none());
    }

    #[test]
    fn diverged_text_overrides_stale_words_without_highlight() {
        let sub = SubtitleOverlay {
            cue_id: "c1".into(),
            text: "new text".into(),
            words: vec!["old".into(), "text".into()],
            active_word_index: Some(0),
        };
        let (display, hl) = build_display_and_highlight(&sub);
        assert_eq!(display, "new text");
        assert!(hl.is_none());
    }
}
