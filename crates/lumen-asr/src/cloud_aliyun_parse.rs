//! Response deserialization and timestamp parsing for Aliyun DashScope ASR.

use lumen_ir::{TimeUs, WordSpan};
use serde::Deserialize;

use crate::cloud_http::normalize_cloud_segments;
use crate::error::AsrError;
use crate::schema::{TranscriptDocument, TranscriptSegment, validate_transcript};

#[derive(Deserialize)]
pub(crate) struct PolicyEnvelope {
    pub(crate) data: PolicyData,
}

#[derive(Deserialize)]
pub(crate) struct PolicyData {
    pub(crate) upload_host: String,
    pub(crate) upload_dir: String,
    pub(crate) oss_access_key_id: String,
    pub(crate) policy: String,
    pub(crate) signature: String,
    #[serde(default)]
    pub(crate) x_oss_object_acl: String,
    #[serde(default)]
    pub(crate) x_oss_forbid_overwrite: String,
}

#[derive(Deserialize)]
pub(crate) struct SubmitEnvelope {
    pub(crate) output: SubmitOutput,
}

#[derive(Deserialize)]
pub(crate) struct SubmitOutput {
    pub(crate) task_id: String,
}

#[derive(Deserialize)]
pub(crate) struct TaskEnvelope {
    pub(crate) output: TaskOutput,
}

#[derive(Deserialize)]
pub(crate) struct TaskOutput {
    pub(crate) task_status: String,
    #[serde(default)]
    pub(crate) message: Option<String>,
    #[serde(default)]
    pub(crate) results: Vec<TaskResultItem>,
}

#[derive(Deserialize)]
pub(crate) struct TaskResultItem {
    #[serde(default)]
    pub(crate) transcription_url: Option<String>,
}

#[derive(Deserialize)]
struct TranscriptionFile {
    #[serde(default)]
    transcripts: Vec<ChannelTranscript>,
}

#[derive(Deserialize)]
struct ChannelTranscript {
    #[serde(default)]
    text: String,
    #[serde(default)]
    sentences: Vec<DashSentence>,
}

#[derive(Deserialize)]
struct DashSentence {
    #[serde(default)]
    text: String,
    #[serde(default)]
    begin_time: i64,
    #[serde(default)]
    end_time: i64,
    #[serde(default)]
    words: Vec<DashWord>,
}

#[derive(Deserialize)]
struct DashWord {
    #[serde(default)]
    text: String,
    #[serde(default)]
    punctuation: String,
    #[serde(default)]
    begin_time: i64,
    #[serde(default)]
    end_time: i64,
}

pub(crate) fn parse_dashscope_result(
    body: &[u8],
    model: &str,
    lang: &str,
    max_us: TimeUs,
) -> Result<TranscriptDocument, AsrError> {
    let file: TranscriptionFile = serde_json::from_slice(body)?;
    let mut raw_segments = Vec::new();
    if let Some(ch) = file.transcripts.into_iter().next() {
        if !ch.sentences.is_empty() {
            for s in ch.sentences {
                let words = s
                    .words
                    .into_iter()
                    .filter(|w| !w.text.is_empty() || !w.punctuation.is_empty())
                    .map(|w| WordSpan {
                        word: format!("{}{}", w.text.trim(), w.punctuation),
                        source: [
                            TimeUs(w.begin_time.saturating_mul(1000)),
                            TimeUs(w.end_time.saturating_mul(1000)),
                        ],
                        confidence: 0.95,
                        corrected_from: None,
                    })
                    .collect();
                raw_segments.push(TranscriptSegment {
                    source: [
                        TimeUs(s.begin_time.saturating_mul(1000)),
                        TimeUs(s.end_time.saturating_mul(1000)),
                    ],
                    text: s.text,
                    words,
                });
            }
        } else if !ch.text.trim().is_empty() {
            raw_segments.push(TranscriptSegment {
                source: [TimeUs(0), max_us],
                text: ch.text,
                words: Vec::new(),
            });
        }
    }
    let doc = TranscriptDocument {
        engine: "aliyun".into(),
        model: model.into(),
        language: lang.into(),
        segments: normalize_cloud_segments(raw_segments, max_us),
    };
    validate_transcript(&doc, Some(max_us))?;
    Ok(doc)
}
