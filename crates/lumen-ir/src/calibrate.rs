//! Deterministic L1 screen-context vocabulary calibration (ADR-0004, decision P8).
//!
//! Uses `±3s` screen terms from `telemetry/semantic.jsonl` with CJK pinyin
//! homophone/near-homophone matching (MIT `pinyin`) and English phonetic /
//! Damerau-Levenshtein distance. Every rewrite records `corrected_from`.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::calibrate_match::{match_word, try_merge_cjk_pair};
use crate::model::{Segment, SegmentAnchor};
use crate::payload::{Payload, WordSpan};
use crate::time::TimeUs;

/// Window half-width around each subtitle cue when collecting screen terms (`±3s`).
pub const CALIBRATION_WINDOW_US: i64 = 3_000_000;

/// Screen terms captured at one telemetry timestamp.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SemanticVocabEntry {
    pub t_us: TimeUs,
    pub terms: Vec<String>,
}

/// Reason why a word span was rewritten against the screen vocabulary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CalibrationReason {
    PinyinExactHomophone,
    PinyinNearHomophone,
    EnglishPhoneticMatch,
    EnglishCaseStyle,
}

/// Audit entry describing one proposed screen-vocabulary correction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CalibrationChange {
    pub cue_id: String,
    pub word_index: usize,
    pub original: String,
    pub replacement: String,
    pub reason: CalibrationReason,
    pub confidence: f32,
}

/// Outcome of running L1 calibration across a subtitle segment slice.
#[derive(Debug, Clone, PartialEq)]
pub struct CalibrationReport {
    pub segments: Vec<Segment>,
    pub changes: Vec<CalibrationChange>,
}

#[derive(Deserialize)]
struct RawSemanticLine {
    t_us: i64,
    #[serde(default)]
    vocabulary: Vec<String>,
    #[serde(default)]
    element: Option<RawNamed>,
    #[serde(default)]
    container: Option<RawNamed>,
    #[serde(default)]
    window: Option<RawNamed>,
}

#[derive(Deserialize)]
struct RawNamed {
    #[serde(default)]
    name: Option<String>,
}

/// Extracts timestamped, deduplicated screen terms from `telemetry/semantic.jsonl`.
pub fn parse_semantic_vocabulary(jsonl: &[u8]) -> Vec<SemanticVocabEntry> {
    let Ok(text) = std::str::from_utf8(jsonl) else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(raw) = serde_json::from_str::<RawSemanticLine>(trimmed) else {
            continue;
        };
        let mut set = BTreeSet::new();
        for term in raw.vocabulary {
            push_term(&mut set, &term);
        }
        for named in [raw.element, raw.container, raw.window]
            .into_iter()
            .flatten()
        {
            if let Some(name) = named.name {
                push_term(&mut set, &name);
                for tok in name.split(|c: char| c.is_whitespace() || matches!(c, '/' | ':' | '|')) {
                    push_term(&mut set, tok);
                }
            }
        }
        if !set.is_empty() {
            entries.push(SemanticVocabEntry {
                t_us: TimeUs(raw.t_us),
                terms: set.into_iter().collect(),
            });
        }
    }
    entries
}

fn push_term(set: &mut BTreeSet<String>, raw: &str) {
    let t = raw.trim();
    if t.chars().count() >= 2 {
        set.insert(t.to_owned());
    }
}

/// Joins subtitle words with spaces only between adjacent ASCII alphanumeric tokens.
pub fn join_subtitle_words(words: &[WordSpan]) -> String {
    let mut out = String::new();
    for (i, w) in words.iter().enumerate() {
        if i > 0 {
            let prev = &words[i - 1].word;
            let prev_latin = prev
                .chars()
                .last()
                .is_some_and(|c| c.is_ascii_alphanumeric());
            let next_latin = w
                .word
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric());
            if prev_latin && next_latin {
                out.push(' ');
            }
        }
        out.push_str(&w.word);
    }
    out
}

/// Runs deterministic L1 calibration over subtitle cues using screen vocabulary within `±3s`.
pub fn calibrate_subtitles(
    segments: &[Segment],
    semantic_entries: &[SemanticVocabEntry],
) -> CalibrationReport {
    let mut out_segments = Vec::with_capacity(segments.len());
    let mut changes = Vec::new();

    for seg in segments {
        let mut next_seg = seg.clone();
        if let (SegmentAnchor::Derived { anchor }, Payload::Subtitle { text, words }) =
            (&next_seg.anchor, &mut next_seg.payload)
        {
            let terms = collect_window_terms(anchor.source, semantic_entries);
            if !terms.is_empty() {
                let mut new_words = Vec::with_capacity(words.len());
                let mut modified = false;
                let mut i = 0;
                while i < words.len() {
                    if i + 1 < words.len()
                        && let Some((merged, reason)) =
                            try_merge_cjk_pair(&words[i], &words[i + 1], &terms)
                    {
                        changes.push(CalibrationChange {
                            cue_id: next_seg.id.clone(),
                            word_index: new_words.len(),
                            original: merged.corrected_from.clone().unwrap_or_default(),
                            replacement: merged.word.clone(),
                            reason,
                            confidence: merged.confidence,
                        });
                        new_words.push(merged);
                        modified = true;
                        i += 2;
                        continue;
                    }
                    let mut w = words[i].clone();
                    if w.corrected_from.is_none()
                        && let Some((replacement, reason)) =
                            match_word(&w.word, w.confidence, &terms)
                    {
                        changes.push(CalibrationChange {
                            cue_id: next_seg.id.clone(),
                            word_index: new_words.len(),
                            original: w.word.clone(),
                            replacement: replacement.clone(),
                            reason,
                            confidence: w.confidence,
                        });
                        w.corrected_from = Some(w.word);
                        w.word = replacement;
                        modified = true;
                    }
                    new_words.push(w);
                    i += 1;
                }
                if modified {
                    *words = new_words;
                    *text = join_subtitle_words(words);
                }
            }
        }
        out_segments.push(next_seg);
    }

    CalibrationReport {
        segments: out_segments,
        changes,
    }
}

fn collect_window_terms(source: [TimeUs; 2], entries: &[SemanticVocabEntry]) -> Vec<String> {
    let lo = source[0].0.saturating_sub(CALIBRATION_WINDOW_US);
    let hi = source[1].0.saturating_add(CALIBRATION_WINDOW_US);
    let mut set = BTreeSet::new();
    for entry in entries {
        if entry.t_us.0 >= lo && entry.t_us.0 <= hi {
            for term in &entry.terms {
                set.insert(term.clone());
            }
        }
    }
    set.into_iter().collect()
}
