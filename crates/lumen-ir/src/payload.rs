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

/// Supported Tier 2 annotation primitives (architecture §6.2 pass 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationKind {
    Blur,
    Mosaic,
    Highlight,
    Arrow,
}

fn default_annotation_color() -> String {
    "#f59e0b".into()
}

fn default_annotation_strength() -> f32 {
    0.5
}

fn is_false(v: &bool) -> bool {
    !*v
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
        /// Enables AI portrait background cutout (DirectML ONNX / fallback oval matte).
        #[serde(default, skip_serializing_if = "is_false")]
        cutout: bool,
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
    Annotation {
        kind: AnnotationKind,
        /// Blur/Mosaic/Highlight: normalized `[x, y, w, h]`; Arrow: `[x0, y0, x1, y1]`.
        rect: [f32; 4],
        #[serde(default = "default_annotation_color")]
        color: String,
        #[serde(default = "default_annotation_strength")]
        strength: f32,
    },
}
