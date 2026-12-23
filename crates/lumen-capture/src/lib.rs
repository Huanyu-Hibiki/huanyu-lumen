//! `lumen-capture` — the Windows semantic capture loop (M3-1, architecture §8).
//!
//! Everything the recorder produces must land in the same schemas the xtask
//! sample generator writes, so a real recording opens through
//! [`ProjectPackage::open_and_verify`] like the sample does. Time fields are
//! raw `i64` microseconds everywhere (时间铁律).

mod camera_worker;
pub mod classify;
pub mod clock;
pub mod finalize;
mod finalize_derive;
pub mod mouse;
pub mod ocr;
mod ocr_text;
pub mod probe;
pub mod screen;
pub mod segmented;
pub mod semantic;
pub mod session;
mod session_worker;
pub mod sync;
pub mod telemetry;
pub mod wgc;
mod wgc_readback;
pub mod window_exclusion;

pub use classify::{RectPx, control_type_english, is_named, sane_bounds};
pub use clock::{QpcClock, QpcOrigin};
pub use finalize::{
    FinalizeInput, FinalizedPackage, GENERATOR_NAME, RECORDING_DIR, RecordedAudioTrack,
    RecordedCameraTrack, SEGMENTS_SUBDIR, SESSION_META_REL, SessionMeta, filter_readable_segments,
    finalize_recording, recover_recording, sanitize_jsonl_file,
};
pub use mouse::{MouseTracker, MouseTrackerHandle, primary_monitor_map};
pub use ocr::{
    DEFAULT_OCR_MAX_SAMPLES, OcrEngineSeam, OcrEnrichReport, WinRtOcrEngine,
    enrich_package_with_ocr, extract_ocr_vocabulary, select_ocr_timestamps,
};
pub use probe::{ElementInfo, PROBE_THROTTLE, UiaProbe};
pub use screen::{RecorderConfig, RecorderStats, ensure_parent, record_screen};
pub use segmented::{
    DEFAULT_SEGMENT_DURATION_US, SegmentEncoderFactory, SegmentWriterConfig, SegmentedScreenWriter,
    SegmentedWriteSummary, list_committed_segments, mf_encoder_factory,
};
pub use semantic::{SemanticHit, SemanticOutcome, SemanticProbe, missing_semantic_line};
pub use session::{RecordingSession, SessionConfig};
pub use sync::{
    MAX_AV_SYNC_DRIFT_US, SyncReport, TrackSyncMetrics, evaluate_sync, nearest_frame_offset_us,
};
pub use telemetry::{ScreenMap, TelemetryEvent, TelemetryWriter, telemetry_line};
pub use wgc::{WgcFrame, WinWgcCapture};
pub use window_exclusion::{
    CaptureExclusionGuard, is_window_capture_excluded, set_window_capture_excluded,
};

#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    #[error("os: {0}")]
    Os(String),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("media: {0}")]
    Media(#[from] lumen_media::EncoderError),
    #[error("audio: {0}")]
    Audio(#[from] lumen_media::AudioCaptureError),
    #[error("camera: {0}")]
    Camera(#[from] lumen_media::CameraError),
    #[error("remux: {0}")]
    Remux(#[from] lumen_media::RemuxError),
    #[error("package: {0}")]
    Package(#[from] lumen_ir::PackageError),
    #[error("store: {0}")]
    Store(#[from] lumen_ir::StoreError),
    #[error("windows: {0}")]
    Windows(#[from] windows::core::Error),
    /// The WGC session started cleanly with no readback errors, yet no frames
    /// arrived within the recording window.
    #[error("no frames captured: {0}")]
    NoFrames(String),
}
