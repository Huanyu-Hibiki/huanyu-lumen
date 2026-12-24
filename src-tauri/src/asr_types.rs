//! DTO types exported by [`crate::asr_service`] (split so both files stay <= 400 lines).

use lumen_asr::{AsrJobStatus, ModelStatus};
use serde::Serialize;

use crate::timeline_session::TimelineState;

/// Model download state exposed to the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadState {
    Idle,
    Downloading,
    Failed,
}

/// Snapshot of the active or most recent model download.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DownloadSnapshot {
    pub state: DownloadState,
    pub model_id: Option<String>,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub error: Option<String>,
}

impl Default for DownloadSnapshot {
    fn default() -> Self {
        Self {
            state: DownloadState::Idle,
            model_id: None,
            downloaded_bytes: 0,
            total_bytes: None,
            error: None,
        }
    }
}

/// Combined status snapshot for ASR backend, cloud provider, models, job, and download.
#[derive(Debug, Clone, Serialize)]
pub struct AsrOverview {
    pub provider: String,
    pub cloud_configured: bool,
    pub backend: String,
    pub engine_available: bool,
    pub models_dir: String,
    pub models: Vec<ModelStatus>,
    pub job: AsrJobStatus,
    pub download: DownloadSnapshot,
}

/// Outcome of polling the background ASR job and applying completed results to the timeline.
#[derive(Debug, Serialize)]
pub struct AsrPollResult {
    pub job: AsrJobStatus,
    pub applied: bool,
    pub timeline_state: Option<TimelineState>,
}
