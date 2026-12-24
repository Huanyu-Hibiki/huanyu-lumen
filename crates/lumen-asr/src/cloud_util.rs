//! Pure-Rust utility helpers shared by Cloud ASR adapters (zero extra deps).

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use lumen_ir::TimeUs;

use crate::schema::TranscriptSegment;

/// Pure-Rust RFC 4648 Base64 encoder (zero extra dependencies).
pub fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 {
            u32::from(chunk[1])
        } else {
            0
        };
        let b2 = if chunk.len() > 2 {
            u32::from(chunk[2])
        } else {
            0
        };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// Generates a random-looking v4-style request identifier without extra deps.
pub fn pseudo_request_id() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = u64::from(std::process::id());
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let ns64 = (ns >> 16) as u64;
    format!(
        "{:08x}-{:04x}-4{:03x}-8{:03x}-{:012x}",
        (ns & 0xFFFF_FFFF) as u32,
        ((ns >> 32) & 0xFFFF) as u16,
        ((ns >> 48) & 0x0FFF) as u16,
        (pid ^ seq) & 0x0FFF,
        (ns64 ^ (pid << 16) ^ seq) & 0xFFFF_FFFF_FFFF
    )
}

/// Clamps cloud timestamps into `[0, max_us]` and enforces strict monotonic
/// non-overlapping segments and words so `validate_transcript` always passes.
pub fn normalize_cloud_segments(
    raw: Vec<TranscriptSegment>,
    max_us: TimeUs,
) -> Vec<TranscriptSegment> {
    let cap = max_us.0.max(0);
    let mut prev_seg_end = 0_i64;
    let mut out = Vec::with_capacity(raw.len());
    for mut seg in raw {
        let s0 = seg.source[0].0.clamp(prev_seg_end, cap);
        let s1 = seg.source[1].0.clamp(s0, cap);
        let mut prev_word_end = s0;
        for word in &mut seg.words {
            let w0 = word.source[0].0.clamp(prev_word_end, s1);
            let w1 = word.source[1].0.clamp(w0, s1);
            word.source = [TimeUs(w0), TimeUs(w1)];
            if !word.confidence.is_finite() {
                word.confidence = 0.9;
            } else {
                word.confidence = word.confidence.clamp(0.0, 1.0);
            }
            prev_word_end = w1;
        }
        seg.source = [TimeUs(s0), TimeUs(s1)];
        prev_seg_end = s1;
        if !seg.text.trim().is_empty() || !seg.words.is_empty() {
            out.push(seg);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumen_ir::WordSpan;

    #[test]
    fn base64_matches_rfc4648_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn normalizes_overlapping_and_out_of_bounds_segments() {
        let raw = vec![
            TranscriptSegment {
                source: [TimeUs(-500), TimeUs(2_000)],
                text: "one".into(),
                words: vec![
                    WordSpan {
                        word: "o".into(),
                        source: [TimeUs(-10), TimeUs(1_500)],
                        confidence: f32::NAN,
                        corrected_from: None,
                    },
                    WordSpan {
                        word: "ne".into(),
                        source: [TimeUs(1_000), TimeUs(3_000)],
                        confidence: 1.5,
                        corrected_from: None,
                    },
                ],
            },
            TranscriptSegment {
                source: [TimeUs(1_200), TimeUs(9_999)],
                text: "two".into(),
                words: vec![],
            },
        ];
        let norm = normalize_cloud_segments(raw, TimeUs(5_000));
        assert_eq!(norm[0].source, [TimeUs(0), TimeUs(2_000)]);
        assert_eq!(norm[0].words[0].source, [TimeUs(0), TimeUs(1_500)]);
        assert_eq!(norm[0].words[1].source, [TimeUs(1_500), TimeUs(2_000)]);
        assert_eq!(norm[0].words[1].confidence, 1.0);
        assert_eq!(norm[1].source, [TimeUs(2_000), TimeUs(5_000)]);
    }
}
