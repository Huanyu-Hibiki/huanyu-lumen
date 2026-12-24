//! [`SessionConfig`] — plain recording parameters for [`crate::session::RecordingSession`].
//! Kept apart from `session.rs` so the session coordinator stays within the
//! 400-line guardrail now that both Windows and macOS backends live in it.

use std::path::PathBuf;
use std::time::Duration;

use crate::segmented::DEFAULT_SEGMENT_DURATION_US;

#[derive(Debug, Clone)]
pub struct SessionConfig {
    pub project_dir: PathBuf,
    pub project_id: String,
    pub fps: u32,
    pub bitrate_bps: u32,
    pub segment_duration_us: i64,
    pub telemetry_flush_interval: Duration,
    pub enable_input_telemetry: bool,
    /// Processes excluded from `SemanticProbe` point queries (ADR-0006).
    pub disabled_pids: Vec<u32>,
    /// Processes excluded from OS screen video capture (defaults to self PID).
    pub excluded_capture_pids: Vec<u32>,
    pub enable_mic: bool,
    pub enable_system_audio: bool,
    pub enable_camera: bool,
    pub camera_bitrate_bps: u32,
}

impl SessionConfig {
    pub fn new(project_dir: impl Into<PathBuf>, project_id: impl Into<String>) -> Self {
        Self {
            project_dir: project_dir.into(),
            project_id: project_id.into(),
            fps: 30,
            bitrate_bps: 8_000_000,
            segment_duration_us: DEFAULT_SEGMENT_DURATION_US,
            telemetry_flush_interval: Duration::from_millis(250),
            enable_input_telemetry: true,
            disabled_pids: Vec::new(),
            excluded_capture_pids: vec![std::process::id()],
            enable_mic: false,
            enable_system_audio: false,
            enable_camera: false,
            camera_bitrate_bps: 4_000_000,
        }
    }

    pub fn with_av(mut self, mic: bool, system_audio: bool, camera: bool) -> Self {
        self.enable_mic = mic;
        self.enable_system_audio = system_audio;
        self.enable_camera = camera;
        self
    }
}
