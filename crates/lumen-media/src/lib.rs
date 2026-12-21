//! `lumen-media` — media engine for `huanyu-lumen`.
//!
//! Decision T1 / T5: hardware codecs go through OS frameworks only (Media Foundation on
//! Windows, VideoToolbox on macOS); no GPL codecs. This crate owns the [`VideoEncoder`]
//! seam and the colour math the GPU composer expects (NV12, BT.709 limited range).

pub mod color;
pub mod encoder;
#[cfg(windows)]
pub mod mf;

pub use encoder::{EncoderConfig, EncoderError, NullEncoder, VideoEncoder};
#[cfg(windows)]
pub use mf::{WinMfEncoder, mp4_duration_seconds, mp4_top_level_boxes};
