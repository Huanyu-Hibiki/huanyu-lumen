use std::path::PathBuf;
use std::time::Duration;

use lumen_ir::{TimeUs, WordSpan};

use crate::audio::{Pcm16k, VadConfig, detect_speech_spans};
use crate::error::AsrError;
use crate::models::CancelToken;
use crate::schema::{TranscriptDocument, TranscriptSegment, validate_transcript};

/// Language hint passed to an [`AsrEngine`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum LanguageHint {
    #[default]
    Auto,
    Code(String),
}

impl LanguageHint {
    pub fn as_whisper_arg(&self) -> &str {
        match self {
            LanguageHint::Auto => "auto",
            LanguageHint::Code(code) => code.as_str(),
        }
    }
}

/// Request payload sent into [`AsrEngine::transcribe`].
#[derive(Debug, Clone)]
pub struct AsrRequest {
    pub audio: Pcm16k,
    pub model_id: String,
    pub model_path: Option<PathBuf>,
    pub language: LanguageHint,
    pub prompt: Option<String>,
    pub cancel: CancelToken,
}

/// Cross-platform ASR seam (ADR-0004): Vulkan, Metal, and Mock adapters share this contract.
pub trait AsrEngine: Send + Sync {
    fn backend_id(&self) -> &'static str;
    fn is_available(&self) -> bool;
    fn transcribe(&self, request: &AsrRequest) -> Result<TranscriptDocument, AsrError>;
}

#[derive(Debug, Clone)]
enum MockBehavior {
    Document(TranscriptDocument),
    VadBilingual,
    Failing(String),
}

/// Deterministic in-process mock adapter for contract tests and offline workflows.
#[derive(Debug, Clone)]
pub struct MockAsrEngine {
    behavior: MockBehavior,
    delay_ms: u64,
}

impl MockAsrEngine {
    pub fn from_document(doc: TranscriptDocument) -> Self {
        Self {
            behavior: MockBehavior::Document(doc),
            delay_ms: 0,
        }
    }

    pub fn from_vad_bilingual() -> Self {
        Self {
            behavior: MockBehavior::VadBilingual,
            delay_ms: 0,
        }
    }

    pub fn failing(message: impl Into<String>) -> Self {
        Self {
            behavior: MockBehavior::Failing(message.into()),
            delay_ms: 0,
        }
    }

    pub fn with_delay_ms(mut self, delay_ms: u64) -> Self {
        self.delay_ms = delay_ms;
        self
    }
}

impl AsrEngine for MockAsrEngine {
    fn backend_id(&self) -> &'static str {
        "mock"
    }

    fn is_available(&self) -> bool {
        true
    }

    fn transcribe(&self, request: &AsrRequest) -> Result<TranscriptDocument, AsrError> {
        sleep_with_cancel(self.delay_ms, &request.cancel)?;
        let doc = match &self.behavior {
            MockBehavior::Document(doc) => doc.clone(),
            MockBehavior::VadBilingual => synthesize_bilingual(request),
            MockBehavior::Failing(msg) => {
                return Err(AsrError::ProcessFailed {
                    code: Some(1),
                    stderr: msg.clone(),
                });
            }
        };
        validate_transcript(&doc, Some(request.audio.duration_us()))?;
        Ok(doc)
    }
}

fn sleep_with_cancel(delay_ms: u64, cancel: &CancelToken) -> Result<(), AsrError> {
    let mut remaining = delay_ms;
    while remaining > 0 {
        if cancel.is_cancelled() {
            return Err(AsrError::Cancelled);
        }
        let slice = remaining.min(10);
        std::thread::sleep(Duration::from_millis(slice));
        remaining -= slice;
    }
    if cancel.is_cancelled() {
        return Err(AsrError::Cancelled);
    }
    Ok(())
}

const BILINGUAL_LINES: &[&[&str]] = &[
    &["大家好", "，", "欢迎", "来到", "Lumen", "教程"],
    &["点击", "Deploy", "按钮", "部暑", "应用", "吧"],
    &["Then", "check", "the", "build", "logs", "部署日志"],
];

fn synthesize_bilingual(request: &AsrRequest) -> TranscriptDocument {
    let max_dur = request.audio.duration_us();
    let mut spans = detect_speech_spans(&request.audio, VadConfig::default());
    if spans.is_empty() && max_dur.0 > 0 {
        spans.push(crate::audio::SpeechSpan {
            start_us: TimeUs(0),
            end_us: max_dur,
        });
    }
    let segments = spans
        .iter()
        .enumerate()
        .map(|(idx, span)| {
            let vocab = BILINGUAL_LINES[idx % BILINGUAL_LINES.len()];
            let total = (span.end_us.0 - span.start_us.0).max(0);
            let count = vocab.len() as i64;
            let mut words = Vec::with_capacity(vocab.len());
            for (wi, &word) in vocab.iter().enumerate() {
                let s = span.start_us.0 + (total * wi as i64) / count;
                let e = span.start_us.0 + (total * (wi as i64 + 1)) / count;
                let confidence = if word == "部暑" { 0.62 } else { 0.95 };
                words.push(WordSpan {
                    word: word.to_owned(),
                    source: [TimeUs(s), TimeUs(e.max(s))],
                    confidence,
                    corrected_from: None,
                });
            }
            TranscriptSegment {
                source: [span.start_us, span.end_us],
                text: join_display_words(vocab),
                words,
            }
        })
        .collect();
    TranscriptDocument {
        engine: "mock".to_owned(),
        model: request.model_id.clone(),
        language: match &request.language {
            LanguageHint::Auto => "zh+en".to_owned(),
            LanguageHint::Code(code) => code.clone(),
        },
        segments,
    }
}

fn join_display_words(words: &[&str]) -> String {
    let mut out = String::new();
    for (i, &w) in words.iter().enumerate() {
        if i > 0 {
            let prev = words[i - 1];
            let is_latin = |s: &str| s.chars().next().is_some_and(|c| c.is_ascii_alphabetic());
            let is_punct = |s: &str| s.chars().next().is_some_and(|c| !c.is_alphanumeric());
            if is_latin(prev) && is_latin(w) && !is_punct(w) {
                out.push(' ');
            }
        }
        out.push_str(w);
    }
    out
}
