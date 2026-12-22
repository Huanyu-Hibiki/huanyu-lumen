use lumen_ir::{AnchorKind, Payload, Segment, SegmentAnchor, SourceAnchor, TimeUs, WordSpan};
use serde::{Deserialize, Serialize};

use crate::error::AsrError;

/// On-disk schema matching `.lumenproj/transcript/raw.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscriptDocument {
    pub engine: String,
    pub model: String,
    pub language: String,
    pub segments: Vec<TranscriptSegment>,
}

/// One utterance segment in Source Time microseconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscriptSegment {
    pub source: [TimeUs; 2],
    pub text: String,
    pub words: Vec<WordSpan>,
}

/// Enforces non-negative, bounded, monotonically non-overlapping timestamps
/// and finite `[0.0, 1.0]` confidences across all segments and words.
pub fn validate_transcript(
    doc: &TranscriptDocument,
    max_duration_us: Option<TimeUs>,
) -> Result<(), AsrError> {
    let mut prev_seg_end = TimeUs(0);
    for (seg_idx, seg) in doc.segments.iter().enumerate() {
        let [s0, s1] = seg.source;
        if s0.0 < 0 || s1.0 < 0 {
            return Err(AsrError::OutOfBoundsTimestamp {
                detail: format!(
                    "segment {seg_idx} has negative timestamp [{}, {}]",
                    s0.0, s1.0
                ),
            });
        }
        if s0 > s1 {
            return Err(AsrError::NonMonotonicTimestamp {
                detail: format!("segment {seg_idx} start {} > end {}", s0.0, s1.0),
            });
        }
        if s0 < prev_seg_end {
            return Err(AsrError::NonMonotonicTimestamp {
                detail: format!(
                    "segment {seg_idx} start {} precedes previous end {}",
                    s0.0, prev_seg_end.0
                ),
            });
        }
        if let Some(max) = max_duration_us
            && s1 > max
        {
            return Err(AsrError::OutOfBoundsTimestamp {
                detail: format!("segment {seg_idx} end {} exceeds duration {}", s1.0, max.0),
            });
        }
        let mut prev_word_end = s0;
        for (word_idx, word) in seg.words.iter().enumerate() {
            if !word.confidence.is_finite() || !(0.0..=1.0).contains(&word.confidence) {
                return Err(AsrError::InvalidConfidence {
                    word: word.word.clone(),
                    confidence: word.confidence,
                });
            }
            let [w0, w1] = word.source;
            if w0.0 < 0 || w1.0 < 0 || w0 < s0 || w1 > s1 {
                return Err(AsrError::OutOfBoundsTimestamp {
                    detail: format!(
                        "segment {seg_idx} word {word_idx} `{}` [{}, {}] outside [{}, {}]",
                        word.word, w0.0, w1.0, s0.0, s1.0
                    ),
                });
            }
            if w0 > w1 {
                return Err(AsrError::NonMonotonicTimestamp {
                    detail: format!(
                        "segment {seg_idx} word {word_idx} `{}` start {} > end {}",
                        word.word, w0.0, w1.0
                    ),
                });
            }
            if w0 < prev_word_end {
                return Err(AsrError::NonMonotonicTimestamp {
                    detail: format!(
                        "segment {seg_idx} word {word_idx} `{}` start {} precedes previous end {}",
                        word.word, w0.0, prev_word_end.0
                    ),
                });
            }
            prev_word_end = w1;
        }
        prev_seg_end = s1;
    }
    Ok(())
}

/// Converts a transcript into source-anchored `lumen-ir` subtitle track segments.
pub fn transcript_to_subtitle_segments(
    doc: &TranscriptDocument,
    material_id: &str,
) -> Vec<Segment> {
    doc.segments
        .iter()
        .enumerate()
        .map(|(i, seg)| Segment {
            id: format!("u{}", i + 1),
            anchor: SegmentAnchor::Derived {
                anchor: SourceAnchor {
                    kind: AnchorKind::Source,
                    material_id: material_id.to_owned(),
                    source: seg.source,
                },
            },
            payload: Payload::Subtitle {
                text: seg.text.clone(),
                words: seg.words.clone(),
            },
        })
        .collect()
}
