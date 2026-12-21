//! `lumen-ir` — pure domain core for `huanyu-lumen` (Project IR v2).
//!
//! Hard invariants (architecture §5.3):
//! - every time field is an `i64` microsecond [`TimeUs`]; no float, no milliseconds;
//! - media tracks (`main_video / camera / audio`) store `source` + `speed` and are laid
//!   out tightly from timeline zero; derived tracks persist a source anchor only;
//! - all timeline coordinates are *projected* by pure functions, never stored.
//!
//! This crate must stay free of OS, GPU and async-runtime dependencies.

pub mod model;
pub mod projection;
pub mod time;

pub use model::{
    Material, MaterialKind, Payload, ProjectIr, SCHEMA_VERSION, Segment, Track, TrackKind,
};
pub use projection::{project_source_to_timeline, project_timeline_to_source};
pub use time::TimeUs;
