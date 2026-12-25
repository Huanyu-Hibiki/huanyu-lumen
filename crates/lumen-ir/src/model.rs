use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::payload::Payload;
use crate::time::TimeUs;

/// Schema major version for `.lumenproj/project.json` (architecture §5.2).
pub const SCHEMA_VERSION: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaterialKind {
    ScreenVideo,
    CameraVideo,
    MicAudio,
    SystemAudio,
}

/// Read-only media asset, decoupled from tracks and referenced by stable ID.
///
/// Field order matches the §5.2 literal so the canonical serialization *is* the design
/// document (only the `materials` map is key-sorted); this keeps `project_fingerprint`
/// reproducible by independent tools.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Material {
    pub kind: MaterialKind,
    pub rel_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_rate: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channels: Option<u32>,
    pub duration_us: TimeUs,
    /// Offset of this track's source zero relative to the recording base `t0`.
    pub origin_us: TimeUs,
    /// Present for screen video (explicitly `false` when the cursor is composited later,
    /// never baked); omitted for camera and audio materials, as in the §5.2 literal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_cursor_baked: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackgroundKind {
    Gradient,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Background {
    pub kind: BackgroundKind,
    pub angle_deg: u16,
    pub stops: Vec<String>,
}

/// How the main screen video is fitted inside the canvas stage (v0.2 multi-aspect).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FramingMode {
    FitCard,
    SmartCrop,
}

impl FramingMode {
    /// Returns the default framing mode for a canvas aspect label.
    pub fn default_for_aspect(aspect: &str) -> Self {
        match aspect {
            "9:16" | "1:1" => FramingMode::SmartCrop,
            _ => FramingMode::FitCard,
        }
    }
}

/// Supported canvas aspect labels for v0.2 multi-aspect output.
pub const VALID_CANVAS_ASPECTS: [&str; 3] = ["16:9", "9:16", "1:1"];

/// Returns the canonical even pixel dimensions `(width, height)` for an aspect label.
pub fn canonical_canvas_dimensions(aspect: &str) -> Option<(u32, u32)> {
    match aspect {
        "16:9" => Some((1920, 1080)),
        "9:16" => Some((1080, 1920)),
        "1:1" => Some((1080, 1080)),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// Canvas aspect label (`"16:9"`, `"9:16"`, or `"1:1"`); v0.1 is always `"16:9"` (decision P4).
    pub aspect: String,
    pub background: Background,
    pub padding_ratio: f32,
    pub corner_radius_px: f32,
    pub shadow_intensity: f32,
    /// Optional v0.2 framing mode; omitted in v0.1 files and derived from `aspect`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub framing_mode: Option<FramingMode>,
}

impl Canvas {
    /// Effective framing mode, defaulting from [`Canvas::aspect`] when omitted.
    pub fn effective_framing_mode(&self) -> FramingMode {
        self.framing_mode
            .unwrap_or_else(|| FramingMode::default_for_aspect(&self.aspect))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Telemetry {
    pub input: String,
    pub semantic: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transcript {
    pub rel_path: String,
    pub model: String,
    pub engine: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CursorStyle {
    pub visible: bool,
    pub smoothing: f32,
    pub size_scale: f32,
    pub click_ripple: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackKind {
    MainVideo,
    Camera,
    Audio,
    Zoom,
    Subtitle,
    Annotation,
    Step,
}

/// The only anchor kind that may be persisted. Timeline (`target`) coordinates are never
/// stored; they are projected on the fly (architecture §5.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnchorKind {
    Source,
}

/// Source Time range on a material, used by derived tracks and markers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceAnchor {
    pub kind: AnchorKind,
    pub material_id: String,
    /// `[start, end]` in the material's Source Time.
    pub source: [TimeUs; 2],
}

/// How a segment is placed: media segments own a material range and a speed; derived
/// segments (zoom / subtitle / step / annotation) carry a [`SourceAnchor`] instead.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SegmentAnchor {
    Media {
        material_id: String,
        /// `[start, end]` in the material's Source Time.
        source: [TimeUs; 2],
        speed: f64,
    },
    Derived {
        anchor: SourceAnchor,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    pub id: String,
    #[serde(flatten)]
    pub anchor: SegmentAnchor,
    pub payload: Payload,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub id: String,
    pub kind: TrackKind,
    pub segments: Vec<Segment>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Marker {
    pub id: String,
    pub anchor: SourceAnchor,
    pub label: String,
}

/// ProjectIr accessors used by the transaction core.
impl ProjectIr {
    pub fn track(&self, kind: TrackKind) -> Option<&Track> {
        self.tracks.iter().find(|t| t.kind == kind)
    }

    pub fn track_mut(&mut self, kind: TrackKind) -> Option<&mut Track> {
        self.tracks.iter_mut().find(|t| t.kind == kind)
    }

    pub fn segment(&self, segment_id: &str) -> Option<&Segment> {
        self.tracks
            .iter()
            .flat_map(|t| t.segments.iter())
            .find(|s| s.id == segment_id)
    }

    pub fn segment_mut(&mut self, segment_id: &str) -> Option<&mut Segment> {
        self.tracks
            .iter_mut()
            .flat_map(|t| t.segments.iter_mut())
            .find(|s| s.id == segment_id)
    }
}

/// Canonical single source of truth stored in `.lumenproj/project.json` (v2).
///
/// Unknown top-level fields are rejected so no field can be silently dropped, which
/// keeps the project fingerprint faithful to the file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectIr {
    pub schema_version: u32,
    pub project_id: String,
    pub canvas: Canvas,
    /// Keyed by material ID; `BTreeMap` keeps serialization deterministic.
    pub materials: BTreeMap<String, Material>,
    pub telemetry: Telemetry,
    pub transcript: Transcript,
    pub tracks: Vec<Track>,
    pub cursor: CursorStyle,
    pub markers: Vec<Marker>,
}
