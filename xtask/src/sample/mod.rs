//! `sample gen`: the standard 30s 1080p60 `.lumenproj` fixture (plan M0-3).
//!
//! - [`script`]: the literal screenplay — pages, clicks, probes, subtitles;
//! - [`script_io`]: serializes the screenplay into `input.jsonl`, `semantic.jsonl`,
//!   `transcript/raw.json` and the subtitle track;
//! - [`render`]: deterministic frame synthesis for the screen and camera tracks;
//! - [`audio`]: deterministic 48kHz speech-like signal for the mic track;
//! - [`package`]: assembles everything into a verified `.lumenproj`.

pub mod audio;
pub mod package;
pub mod render;
pub mod script;
pub mod script_io;
