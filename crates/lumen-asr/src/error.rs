use std::io;

use thiserror::Error;

/// Unified error type for `lumen-asr`.
#[derive(Debug, Error)]
pub enum AsrError {
    #[error("not implemented yet: {0}")]
    NotImplemented(&'static str),
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("invalid WAV input: {0}")]
    Wav(String),
    #[error("invalid JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid audio input: {0}")]
    InvalidAudio(String),
    #[error("unknown model id: {0}")]
    UnknownModel(String),
    #[error("model `{0}` is not installed")]
    ModelNotFound(String),
    #[error("SHA-256 mismatch for model `{model_id}`: expected {expected}, actual {actual}")]
    Sha256Mismatch {
        model_id: String,
        expected: String,
        actual: String,
    },
    #[error(
        "size mismatch for model `{model_id}`: expected {expected} bytes, actual {actual} bytes"
    )]
    SizeMismatch {
        model_id: String,
        expected: u64,
        actual: u64,
    },
    #[error("ASR engine `{backend}` unavailable: {hint}")]
    EngineUnavailable { backend: &'static str, hint: String },
    #[error("whisper-cli exited with code {code:?}: {stderr}")]
    ProcessFailed { code: Option<i32>, stderr: String },
    #[error("cloud ASR `{provider}` failed: {detail}")]
    Cloud {
        provider: &'static str,
        detail: String,
    },
    #[error("ASR job cancelled")]
    Cancelled,
    #[error("non-monotonic timestamp: {detail}")]
    NonMonotonicTimestamp { detail: String },
    #[error("out-of-bounds timestamp: {detail}")]
    OutOfBoundsTimestamp { detail: String },
    #[error("invalid confidence {confidence} for word `{word}`")]
    InvalidConfidence { word: String, confidence: f32 },
}
