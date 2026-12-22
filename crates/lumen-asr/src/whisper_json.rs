use lumen_ir::{TimeUs, WordSpan};
use serde::Deserialize;

use crate::error::AsrError;
use crate::schema::{TranscriptDocument, TranscriptSegment, validate_transcript};

#[derive(Deserialize)]
struct CliOutput {
    #[serde(default)]
    result: CliResult,
    #[serde(default)]
    transcription: Vec<CliSegment>,
}

#[derive(Default, Deserialize)]
struct CliResult {
    #[serde(default)]
    language: String,
}

#[derive(Deserialize)]
struct CliOffsets {
    from: i64,
    to: i64,
}

#[derive(Deserialize)]
struct CliSegment {
    offsets: CliOffsets,
    #[serde(default)]
    text: String,
    #[serde(default)]
    tokens: Vec<CliToken>,
}

#[derive(Deserialize)]
struct CliToken {
    text: String,
    #[serde(default)]
    offsets: Option<CliOffsets>,
    #[serde(default)]
    p: f32,
}

fn is_special_token(raw: &str) -> bool {
    let t = raw.trim();
    t.is_empty()
        || (t.starts_with("[_") && t.ends_with(']'))
        || (t.starts_with("<|") && t.ends_with("|>"))
}

fn is_ascii_word_piece(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '\'' || c == '-')
}

/// Parses `whisper-cli -ojf` JSON into a validated, strictly monotonic [`TranscriptDocument`].
pub fn parse_whisper_cli_json(
    bytes: &[u8],
    offset_us: TimeUs,
    max_duration_us: TimeUs,
    engine: &str,
    model: &str,
) -> Result<TranscriptDocument, AsrError> {
    let parsed: CliOutput = serde_json::from_slice(bytes)?;
    let max_us = max_duration_us.0.max(0);
    let mut prev_seg_end = 0_i64;
    let mut segments = Vec::with_capacity(parsed.transcription.len());

    for seg in parsed.transcription {
        let seg_start =
            (seg.offsets.from.saturating_mul(1_000) + offset_us.0).clamp(prev_seg_end, max_us);
        let seg_end = (seg.offsets.to.saturating_mul(1_000) + offset_us.0).clamp(seg_start, max_us);

        let mut words: Vec<WordSpan> = Vec::new();
        let mut prev_word_end = seg_start;
        for tok in seg.tokens {
            if is_special_token(&tok.text) {
                continue;
            }
            let has_leading_space = tok.text.starts_with(|c: char| c.is_whitespace());
            let trimmed = tok.text.trim();
            let conf = if tok.p.is_finite() {
                tok.p.clamp(0.0, 1.0)
            } else {
                0.0
            };
            let (raw_s, raw_e) = match tok.offsets {
                Some(off) => (
                    off.from.saturating_mul(1_000) + offset_us.0,
                    off.to.saturating_mul(1_000) + offset_us.0,
                ),
                None => (prev_word_end, seg_end),
            };
            if !has_leading_space
                && let Some(last) = words.last_mut()
                && is_ascii_word_piece(&last.word)
                && is_ascii_word_piece(trimmed)
            {
                last.word.push_str(trimmed);
                last.source[1] = TimeUs(raw_e.clamp(last.source[1].0, seg_end));
                last.confidence = last.confidence.min(conf);
                prev_word_end = last.source[1].0;
                continue;
            }
            let w_start = raw_s.clamp(prev_word_end, seg_end);
            let w_end = raw_e.clamp(w_start, seg_end);
            words.push(WordSpan {
                word: trimmed.to_owned(),
                source: [TimeUs(w_start), TimeUs(w_end)],
                confidence: conf,
                corrected_from: None,
            });
            prev_word_end = w_end;
        }

        segments.push(TranscriptSegment {
            source: [TimeUs(seg_start), TimeUs(seg_end)],
            text: seg.text.trim().to_owned(),
            words,
        });
        prev_seg_end = seg_end;
    }

    let doc = TranscriptDocument {
        engine: engine.to_owned(),
        model: model.to_owned(),
        language: if parsed.result.language.is_empty() {
            "auto".to_owned()
        } else {
            parsed.result.language
        },
        segments,
    };
    validate_transcript(&doc, Some(max_duration_us))?;
    Ok(doc)
}
