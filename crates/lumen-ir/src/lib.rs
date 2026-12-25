//! `lumen-ir` — pure domain core for `huanyu-lumen` (Project IR v2).
//!
//! Hard invariants (architecture §5.3):
//! - every time field is an `i64` microsecond [`TimeUs`]; no float, no milliseconds;
//! - media tracks (`main_video / camera / audio`) store `source` + `speed` and are laid
//!   out tightly from timeline zero; derived tracks persist a source anchor only;
//! - all timeline coordinates are *projected* by pure functions, never stored.
//!
//! This crate must stay free of OS, GPU and async-runtime dependencies.

pub mod calibrate;
mod calibrate_match;
pub mod command;
mod command_media;
pub mod command_ripple;
mod command_steps;
mod command_subtitles;
mod command_validate;
pub mod context;
pub mod cursor_track;
pub mod error;
pub mod eval;
mod eval_extras;
pub mod fingerprint;
pub mod framing;
pub mod model;
pub mod package;
mod package_lock;
pub mod payload;
pub mod projection;
pub mod proposal;
pub mod reframe;
mod reframe_sampler;
pub mod session;
pub mod srt;
pub mod stage_layout;
pub mod steps;
pub mod store;
pub mod time;

pub use calibrate::{
    CALIBRATION_WINDOW_US, CalibrationChange, CalibrationReason, CalibrationReport,
    SemanticVocabEntry, calibrate_subtitles, join_subtitle_words, parse_semantic_vocabulary,
};
pub use command::{ApplyPolicy, Command, Transaction, VALID_CAMERA_LAYOUTS};
pub use command_ripple::{DEFAULT_MIN_PAUSE_US, TranscriptPause, detect_transcript_pauses};
pub use context::{ContextItem, ContextQuery, ProjectContext};
pub use cursor_track::{CursorPoint, CursorTrack, EvaluatedCursor};
pub use error::IrError;
pub use eval::{
    EvaluatedAnnotation, EvaluatedCamera, EvaluatedSubtitle, EvaluatedZoom, annotation_from_rect,
    eval_annotations, eval_camera, eval_subtitle, eval_zoom, manual_zoom_from_rect,
};
pub use fingerprint::{ContextInputs, Fingerprint, context_fingerprint, sha256};
pub use framing::{
    ClickSample, FrameState, NormRect, PIP_CORNERS, PipCorner, PipLayout, ProbeResult, SCALE_MAX,
    SCALE_MIN, SMALL_CONTROL_WIDTH, WEBCAM_DWELL_HYSTERESIS_US, ZoomLayer, ZoomPlan,
    compute_semantic_zoom, solve_webcam_corner,
};
pub use model::{
    AnchorKind, Background, BackgroundKind, Canvas, CursorStyle, FramingMode, Marker, Material,
    MaterialKind, ProjectIr, SCHEMA_VERSION, Segment, SegmentAnchor, SourceAnchor, Telemetry,
    Track, TrackKind, Transcript, VALID_CANVAS_ASPECTS, canonical_canvas_dimensions,
};
pub use package::{Generator, Manifest, PackageError, ProjectPackage};
pub use payload::{AnnotationKind, Payload, WordSpan, ZoomOrigin};
pub use projection::{
    project_source_to_timeline, project_timeline_to_source, segment_timeline_length,
    timeline_duration,
};
pub use proposal::{PENDING_PROPOSAL_PATH, PENDING_PROPOSAL_SCHEMA_VERSION, PendingProposal};
pub use reframe::{ReframeSampler, ViewportCrop, eval_reframe_viewport};
pub use session::{CommitReceipt, CommitStatus, EditorSession, ValidationReport};
pub use srt::export_srt;
pub use stage_layout::{StageLayout, SubtitleSafeArea, WebcamStageSlot, resolve_stage_layout};
pub use steps::{
    CLUSTER_GAP_US, CLUSTER_RADIUS, ClickEvent, cluster_clicks, derive_steps, placeholder_title,
};
pub use store::{DirProjectStore, MemProjectStore, ProjectStore, StoreError, StoredProject};
pub use time::TimeUs;
