//! Pure text, image, and timestamp helpers for idle OCR vocabulary enrichment.

use std::collections::BTreeSet;

use lumen_media::DecodedFrame;
use serde_json::Value;

pub const OCR_PERIODIC_STEP_US: i64 = 4_000_000;
pub const OCR_MIN_GAP_US: i64 = 1_500_000;

fn is_cjk_char(c: char) -> bool {
    ('\u{4E00}'..='\u{9FFF}').contains(&c)
}

/// Collapses ASCII spaces strictly between adjacent CJK characters so WinRT
/// OCR output like `"画 中 画 | 导 出"` becomes `"画中画 | 导出"`, while keeping
/// spaces between English words (`"Settings Export"`).
pub fn collapse_cjk_spaces(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == ' ' {
            let prev = out.chars().last();
            let mut j = i;
            while j < chars.len() && chars[j] == ' ' {
                j += 1;
            }
            let next = chars.get(j).copied();
            if prev.is_some_and(is_cjk_char) && next.is_some_and(is_cjk_char) {
                i = j;
                continue;
            }
            out.push(' ');
            i = j;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn is_ocr_delimiter(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '|' | '/'
                | ':'
                | ';'
                | ','
                | '('
                | ')'
                | '['
                | ']'
                | '{'
                | '}'
                | '<'
                | '>'
                | '"'
                | '\''
                | '!'
                | '?'
                | '，'
                | '。'
                | '：'
                | '；'
                | '、'
                | '（'
                | '）'
                | '【'
                | '】'
        )
}

/// Extracts sorted, deduplicated CJK (`>= 2` chars) and Latin (`>= 3` chars)
/// screen terms from OCR text lines.
pub fn extract_ocr_vocabulary(lines: &[String]) -> Vec<String> {
    let mut set = BTreeSet::new();
    for raw_line in lines {
        let collapsed = collapse_cjk_spaces(raw_line);
        for piece in collapsed.split(is_ocr_delimiter) {
            if piece.is_empty() {
                continue;
            }
            let mut cjk_buf = String::new();
            let mut ascii_buf = String::new();
            let flush_cjk = |buf: &mut String, out: &mut BTreeSet<String>| {
                if buf.chars().count() >= 2 {
                    out.insert(std::mem::take(buf));
                } else {
                    buf.clear();
                }
            };
            let flush_ascii = |buf: &mut String, out: &mut BTreeSet<String>| {
                let trimmed = buf.trim_matches(|c: char| !c.is_ascii_alphanumeric());
                if trimmed.len() >= 3 && trimmed.chars().any(|c| c.is_ascii_alphabetic()) {
                    out.insert(trimmed.to_owned());
                }
                buf.clear();
            };
            for ch in piece.chars() {
                if is_cjk_char(ch) {
                    flush_ascii(&mut ascii_buf, &mut set);
                    cjk_buf.push(ch);
                } else if ch.is_ascii() {
                    flush_cjk(&mut cjk_buf, &mut set);
                    ascii_buf.push(ch);
                } else {
                    flush_cjk(&mut cjk_buf, &mut set);
                    flush_ascii(&mut ascii_buf, &mut set);
                }
            }
            flush_cjk(&mut cjk_buf, &mut set);
            flush_ascii(&mut ascii_buf, &mut set);
        }
    }
    set.into_iter().collect()
}

/// Strips `y_stride` row padding and stretches BT.709 limited-range `[16, 235]`
/// luma to full-range `[0, 255]` grayscale for OCR contrast.
pub fn luma_to_full_range_gray8(frame: &DecodedFrame) -> Vec<u8> {
    let w = frame.width as usize;
    let h = frame.height as usize;
    let stride = frame.y_stride as usize;
    let mut out = Vec::with_capacity(w * h);
    for row in 0..h {
        let start = row * stride;
        if start >= frame.y.len() {
            out.resize(out.len() + w, 0);
            continue;
        }
        let end = (start + w).min(frame.y.len());
        for &y in &frame.y[start..end] {
            let scaled = (u32::from(y.saturating_sub(16)) * 255) / 219;
            out.push(scaled.min(255) as u8);
        }
        if end - start < w {
            out.resize(out.len() + (w - (end - start)), 0);
        }
    }
    out
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn downsample_2x_gray8(width: u32, height: u32, gray: &[u8]) -> (u32, u32, Vec<u8>) {
    let nw = (width / 2).max(1);
    let nh = (height / 2).max(1);
    let sw = width as usize;
    let mut out = Vec::with_capacity((nw * nh) as usize);
    for y in 0..nh as usize {
        let sy = (y * 2).min(height.saturating_sub(1) as usize);
        let sy1 = (sy + 1).min(height.saturating_sub(1) as usize);
        for x in 0..nw as usize {
            let sx = (x * 2).min(width.saturating_sub(1) as usize);
            let sx1 = (sx + 1).min(width.saturating_sub(1) as usize);
            let sum = u32::from(gray[sy * sw + sx])
                + u32::from(gray[sy * sw + sx1])
                + u32::from(gray[sy1 * sw + sx])
                + u32::from(gray[sy1 * sw + sx1]);
            out.push((sum / 4) as u8);
        }
    }
    (nw, nh, out)
}

/// Picks OCR sample timestamps: unnamed/missing clicks first, then periodic
/// fallbacks separated by at least [`OCR_MIN_GAP_US`].
pub fn select_ocr_timestamps(
    semantic_bytes: &[u8],
    duration_us: i64,
    max_samples: usize,
) -> Vec<i64> {
    let dur = duration_us.max(0);
    let cap = max_samples.max(1);
    let mut selected: Vec<i64> = Vec::new();
    let text = String::from_utf8_lossy(semantic_bytes);
    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if v.get("trigger").and_then(Value::as_str) != Some("click") {
            continue;
        }
        let tier = v.get("tier").and_then(Value::as_str).unwrap_or("");
        if tier != "unnamed" && tier != "missing" {
            continue;
        }
        if let Some(t) = v.get("t_us").and_then(Value::as_i64) {
            selected.push(t.clamp(0, dur));
        }
    }
    selected.sort_unstable();
    selected.dedup();
    selected.truncate(cap);

    if dur > 0 && selected.len() < cap {
        let mut t = (dur / 2).min(500_000);
        while t < dur && selected.len() < cap {
            if selected.iter().all(|&s| (s - t).abs() >= OCR_MIN_GAP_US) {
                selected.push(t);
            }
            t = t.saturating_add(OCR_PERIODIC_STEP_US);
        }
    }
    selected.sort_unstable();
    selected.dedup();
    selected.truncate(cap);
    selected
}

pub(crate) fn ocr_semantic_line(t_us: i64, vocabulary: &[String]) -> String {
    serde_json::json!({
        "click_id": Value::Null,
        "container": Value::Null,
        "element": Value::Null,
        "t_us": t_us,
        "tier": "ocr",
        "trigger": "ocr_idle",
        "u": Value::Null,
        "v": Value::Null,
        "vocabulary": vocabulary,
        "window": Value::Null,
    })
    .to_string()
}

pub(crate) fn strip_prior_ocr_lines(semantic_bytes: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(semantic_bytes)
        .lines()
        .filter(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                return false;
            }
            serde_json::from_str::<Value>(trimmed)
                .ok()
                .and_then(|v| v.get("trigger").and_then(Value::as_str).map(str::to_owned))
                .as_deref()
                != Some("ocr_idle")
        })
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collapses_cjk_spaces_and_extracts_mixed_vocabulary() {
        assert_eq!(collapse_cjk_spaces("画 中 画 | 导 出"), "画中画 | 导出");
        assert_eq!(
            collapse_cjk_spaces("Settings Export MP4"),
            "Settings Export MP4"
        );
        let vocab = extract_ocr_vocabulary(&[
            "画 中 画 | 导出MP4".into(),
            "TypeScript, Settings (v2.0)".into(),
        ]);
        for expected in ["画中画", "导出", "MP4", "TypeScript", "Settings", "v2.0"] {
            assert!(
                vocab.contains(&expected.to_owned()),
                "missing {expected} in {vocab:?}"
            );
        }
    }

    #[test]
    fn selects_unnamed_clicks_before_periodic_fallbacks() {
        let jsonl = concat!(
            r#"{"t_us":200000,"tier":"named","trigger":"click"}"#,
            "\n",
            r#"{"t_us":800000,"tier":"unnamed","trigger":"click"}"#,
            "\n",
            r#"{"t_us":6000000,"tier":"missing","trigger":"click"}"#,
            "\n"
        );
        let ts = select_ocr_timestamps(jsonl.as_bytes(), 10_000_000, 4);
        assert!(ts.contains(&800_000));
        assert!(ts.contains(&6_000_000));
        assert!(ts.len() <= 4);
    }

    #[test]
    fn luma_to_full_range_gray8_handles_truncated_buffer_without_panic() {
        let frame = DecodedFrame {
            width: 8,
            height: 4,
            y: vec![100_u8; 10],
            y_stride: 16,
            uv: Vec::new(),
            uv_stride: 16,
            pts_us: 0,
        };
        let gray = luma_to_full_range_gray8(&frame);
        assert_eq!(gray.len(), 32);
        assert!(gray[16..].iter().all(|&v| v == 0));
    }
}
