//! `lumen-capture` — cross-platform semantic capture loop (Windows M3-1 / macOS M3-2).
//!
//! Everything the recorder produces lands in the same schemas the xtask sample
//! generator writes, so a real recording opens through
//! [`ProjectPackage::open_and_verify`] like the sample does. Time fields are
//! raw `i64` microseconds everywhere (时间铁律).

#[cfg(any(windows, target_os = "macos"))]
mod audio_optional;
#[cfg(any(windows, target_os = "macos"))]
mod camera_worker;
pub mod classify;
pub mod clock;
pub mod finalize;
mod finalize_derive;
mod finalize_hash;
mod frame_guard;
#[cfg(target_os = "macos")]
pub mod mac_display_map;
#[cfg(target_os = "macos")]
pub mod mac_mouse;
#[cfg(target_os = "macos")]
pub mod mac_ocr;
#[cfg(target_os = "macos")]
pub mod mac_probe;
#[cfg(target_os = "macos")]
pub mod mac_sck;
#[cfg(target_os = "macos")]
mod mac_sck_audio;
#[cfg(target_os = "macos")]
pub mod mac_sck_sources;
#[cfg(windows)]
pub mod mouse;
pub mod ocr;
mod ocr_text;
#[cfg(any(windows, target_os = "macos"))]
mod platform;
#[cfg(windows)]
pub mod probe;
#[cfg(windows)]
pub mod screen;
pub mod segment_integrity;
pub mod segmented;
#[cfg(any(windows, target_os = "macos"))]
pub mod semantic;
#[cfg(any(windows, target_os = "macos"))]
pub mod session;
#[cfg(any(windows, target_os = "macos"))]
pub mod session_config;
#[cfg(any(windows, target_os = "macos"))]
mod session_worker;
pub mod sync;
pub mod telemetry;
#[cfg(windows)]
pub mod wgc;
#[cfg(windows)]
mod wgc_readback;
#[cfg(windows)]
pub mod win_sources;
#[cfg(windows)]
mod win_windows;
pub mod window_exclusion;

pub use classify::{
    ElementInfo, PROBE_THROTTLE, RectPx, control_type_english, is_named, sane_bounds,
};
pub use clock::{QpcClock, QpcOrigin};
pub use finalize::{
    CAMERA_META_REL, CameraMeta, FinalizeInput, FinalizedPackage, GENERATOR_NAME, RECORDING_DIR,
    RecordedAudioTrack, RecordedCameraTrack, SEGMENTS_SUBDIR, SESSION_META_REL, SessionMeta,
    finalize_recording, recover_recording, sanitize_jsonl_file,
};
#[cfg(target_os = "macos")]
pub use mac_mouse::{
    MouseTracker, MouseTrackerHandle, active_displays, foreground_window_info, primary_monitor_map,
};
#[cfg(target_os = "macos")]
pub use mac_ocr::{MacVisionOcrEngine, render_text_gray8_macos};
#[cfg(target_os = "macos")]
pub use mac_probe::{AxProbe, ax_is_trusted, clip_rect_to_window};
#[cfg(target_os = "macos")]
pub use mac_sck::screen_capture_preflight;
#[cfg(target_os = "macos")]
pub use mac_sck_sources::{list_capture_sources, screen_map_for_target};
#[cfg(windows)]
pub use mouse::{MouseTracker, MouseTrackerHandle, primary_monitor_map};
pub use ocr::{
    DEFAULT_OCR_MAX_SAMPLES, OcrEngineSeam, OcrEnrichReport, WinRtOcrEngine,
    enrich_package_with_ocr, extract_ocr_vocabulary, open_native_ocr_engine, select_ocr_timestamps,
};
#[cfg(windows)]
pub use probe::UiaProbe;
#[cfg(windows)]
pub use screen::{RecorderConfig, RecorderStats, ensure_parent, record_screen};
pub use segment_integrity::{SegmentTolerance, select_readable_segments};
#[cfg(windows)]
pub use segmented::mf_encoder_factory;
pub use segmented::{
    DEFAULT_SEGMENT_DURATION_US, SegmentEncoderFactory, SegmentWriterConfig, SegmentedScreenWriter,
    SegmentedWriteSummary, list_committed_segments, native_encoder_factory,
};
#[cfg(any(windows, target_os = "macos"))]
pub use semantic::{SemanticHit, SemanticOutcome, SemanticProbe, missing_semantic_line};
#[cfg(any(windows, target_os = "macos"))]
pub use session::RecordingSession;
pub use session_config::{
    CaptureDisplayInfo, CaptureSourceCatalog, CaptureTarget, CaptureWindowInfo, SessionConfig,
};
pub use sync::{
    MAX_AV_SYNC_DRIFT_US, SyncReport, TrackSyncMetrics, evaluate_sync, nearest_frame_offset_us,
};
pub use telemetry::{ScreenMap, TelemetryEvent, TelemetryWriter, telemetry_line};
#[cfg(windows)]
pub use wgc::{WgcFrame, WinWgcCapture};
#[cfg(windows)]
pub use win_sources::{list_capture_sources, screen_map_for_target};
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
    #[cfg(windows)]
    #[error("windows: {0}")]
    Windows(#[from] windows::core::Error),
    /// The capture session started cleanly with no readback errors, yet no frames
    /// arrived within the recording window.
    #[error("no frames captured: {0}")]
    NoFrames(String),
}
