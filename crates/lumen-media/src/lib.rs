//! `lumen-media` — media engine for `huanyu-lumen`.
//!
//! Decision T1 / T5: hardware codecs go through OS frameworks only (Media Foundation on
//! Windows, VideoToolbox on macOS); no GPL codecs. This crate owns the [`VideoEncoder`]
//! seam and the colour math the GPU composer expects (NV12, BT.709 limited range).

pub mod color;
pub mod decoder;
pub mod encoder;
pub mod engine;
#[cfg(windows)]
pub mod mf;

pub use decoder::{DecodedFrame, DecoderError, DecoderInfo, FrameDecoder, open_decoder};
pub use encoder::{EncoderConfig, EncoderError, NullEncoder, VideoEncoder};
pub use engine::{
    CACHE_FRAMES, EngineError, EngineStats, FrameHandle, PlaybackEngine, SeekOutcome,
};
#[cfg(windows)]
pub use mf::{WinMfEncoder, mp4_duration_seconds, mp4_top_level_boxes};
