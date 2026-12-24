//! `lumen-asr` — pluggable ASR engine seam (local Whisper + optional Cloud ASR),
//! audio preprocessing, pinned SHA-256 model store, and preemptible P2 worker.
//!
//! Hard constraints (ADR-0004, amended 2026-12-24):
//! - zero in-app LLM BYOK; optional Cloud ASR (Volcengine / Aliyun) uses OS `curl` with `0600` config files;
//! - all timestamps are strictly `lumen_ir::TimeUs(i64)` microseconds;
//! - local models are verified against pinned SHA-256 digests on import and download.

pub mod audio;
pub mod cloud_aliyun;
mod cloud_aliyun_parse;
mod cloud_config;
pub mod cloud_http;
mod cloud_url;
mod cloud_util;
pub mod cloud_volc;
pub mod engine;
pub mod error;
pub mod models;
mod private_file;
pub mod schema;
pub mod whisper_cli;
pub mod whisper_json;
#[cfg(windows)]
mod windows_dacl;
pub mod worker;

pub use audio::{
    Pcm16k, SpeechSpan, VadConfig, WHISPER_SAMPLE_RATE, detect_speech_spans, parse_wav_mono,
    resample_to_16k, write_wav_16k_pcm16,
};
pub use cloud_aliyun::{
    ALIYUN_DEFAULT_BASE_URL, ALIYUN_DEFAULT_MODEL, AliyunAsrEngine, AliyunConfig,
};
pub use cloud_http::{CloudHttpTransport, HttpResponse, MultipartField, SystemCurlTransport};
pub use cloud_volc::{
    VOLC_DEFAULT_ENDPOINT, VOLC_DEFAULT_RESOURCE_ID, VolcengineAsrEngine, VolcengineConfig,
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
#[cfg(windows)]
pub use windows_dacl::{create_private_file, is_owner_only_dacl, restrict_file_to_current_user};
pub use worker::{AsrJobStatus, AsrStage, P2AsrWorker};
