//! `lumen-capture` — the Windows semantic capture loop (M3-1, architecture §8).
//!
//! Everything the recorder produces must land in the same schemas the xtask
//! sample generator writes, so a real recording opens through
//! [`ProjectPackage::open_and_verify`] like the sample does. Time fields are
//! raw `i64` microseconds everywhere (时间铁律).

pub mod classify;
pub mod clock;
pub mod mouse;
pub mod probe;
pub mod semantic;
pub mod telemetry;

pub use classify::{RectPx, control_type_english, is_named, sane_bounds};
pub use clock::{QpcClock, QpcOrigin};
pub use mouse::{MouseTracker, MouseTrackerHandle, primary_monitor_map};
pub use probe::{ElementInfo, PROBE_THROTTLE, UiaProbe};
pub use semantic::{SemanticHit, SemanticOutcome, SemanticProbe, missing_semantic_line};
pub use telemetry::{ScreenMap, TelemetryEvent, TelemetryWriter, telemetry_line};

#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    #[error("os: {0}")]
    Os(String),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}
