use serde::{Deserialize, Serialize};

use crate::time::TimeUs;

/// Who authored a zoom cue. `UserManual` cues are locked: recomputation never overwrites
/// them (decision P7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ZoomOrigin {
    SemanticAuto,
    UserManual,
}

/// One word of a subtitle with its own Source Time span and optional correction trail.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WordSpan {
    pub word: String,
    /// `[start, end]` in the subtitle material's Source Time.
    pub source: [TimeUs; 2],
    pub confidence: f32,
    /// Original ASR text when this word was corrected by screen-vocabulary calibration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corrected_from: Option<String>,
}

/// Type payload of a segment, discriminated by `"type"` (architecture §5.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Payload {
    Plain,
    Camera {
        layout: String,
        shape: String,
        mirror: bool,
        size: f32,
        margin: f32,
    },
    Audio {
        gain_db: f32,
        muted: bool,
    },
    Zoom {
        /// Normalized framing rect `[x, y, w, h]` in screen coordinates (not time).
        rect: [f32; 4],
        scale: f32,
        easing_in_us: TimeUs,
        easing_out_us: TimeUs,
        origin: ZoomOrigin,
    },
    Subtitle {
        text: String,
        words: Vec<WordSpan>,
    },
    Step {
        title: String,
        click_ids: Vec<String>,
    },
}
