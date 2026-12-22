//! `lumen-asr` — local Whisper ASR engine seam, audio preprocessing,
//! pinned SHA-256 model store, and preemptible P2 background worker.
//!
//! Hard constraints (ADR-0004):
//! - zero LLM BYOK and zero cloud ASR calls;
//! - all timestamps are strictly `lumen_ir::TimeUs(i64)` microseconds;
//! - models are verified against pinned SHA-256 digests on import and download.

pub mod audio;
pub mod engine;
pub mod error;
pub mod models;
pub mod schema;
pub mod whisper_cli;
pub mod whisper_json;
pub mod worker;

pub use audio::{
    Pcm16k, SpeechSpan, VadConfig, WHISPER_SAMPLE_RATE, detect_speech_spans, parse_wav_mono,
    resample_to_16k, write_wav_16k_pcm16,
};
pub use engine::{AsrEngine, AsrRequest, LanguageHint, MockAsrEngine};
pub use error::AsrError;
pub use models::{
    BUILTIN_MODELS, CancelToken, DownloadProgress, ModelDownloader, ModelSpec, ModelStatus,
    ModelStore, SystemCurlDownloader, sha256_file,
};
pub use schema::{
    TranscriptDocument, TranscriptSegment, transcript_to_subtitle_segments, validate_transcript,
};
pub use whisper_cli::{
    WhisperCliConfig, WhisperMetalEngine, WhisperVulkanEngine, detect_best_engine,
    discover_whisper_cli, parse_whisper_cli_json,
};
pub use worker::{AsrJobStatus, AsrStage, P2AsrWorker};
