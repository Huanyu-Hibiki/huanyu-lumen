//! [`SessionConfig`] and capture-target/source DTOs shared across Windows and macOS.

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::segmented::DEFAULT_SEGMENT_DURATION_US;

/// Selected recording scope for screen capture.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CaptureTarget {
    #[default]
    PrimaryDisplay,
    Display {
        display_id: u32,
    },
    Window {
        window_id: u32,
        #[serde(default)]
        bounds_logical: Option<[i32; 4]>,
    },
    Region {
        display_id: u32,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    },
}

/// Logical display descriptor returned to the HUD source selector.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaptureDisplayInfo {
    pub display_id: u32,
    pub label: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale_factor: f64,
    pub is_primary: bool,
    /// Optional physical virtual-screen coordinates (populated on Windows so
    /// overlay windows align exactly under mixed-DPI / fractional scaling).
    #[serde(default)]
    pub phys_x: Option<i32>,
    #[serde(default)]
    pub phys_y: Option<i32>,
    #[serde(default)]
    pub phys_width: Option<u32>,
    #[serde(default)]
    pub phys_height: Option<u32>,
}

/// Shareable on-screen application window descriptor (logical coordinates).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureWindowInfo {
    pub window_id: u32,
    pub pid: u32,
    pub app_name: String,
    pub title: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// Owning display ID (populated on Windows to isolate hit-testing under
    /// mixed-DPI displays whose per-monitor logical origins can overlap).
    #[serde(default)]
    pub display_id: Option<u32>,
}

/// Snapshot of shareable displays and open windows for the source picker & overlay.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CaptureSourceCatalog {
    pub displays: Vec<CaptureDisplayInfo>,
    pub windows: Vec<CaptureWindowInfo>,
}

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
    pub target: CaptureTarget,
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
            target: CaptureTarget::PrimaryDisplay,
        }
    }

    pub fn with_av(mut self, mic: bool, system_audio: bool, camera: bool) -> Self {
        self.enable_mic = mic;
        self.enable_system_audio = system_audio;
        self.enable_camera = camera;
        self
    }

    pub fn with_target(mut self, target: CaptureTarget) -> Self {
        self.target = target;
        self
    }
}
