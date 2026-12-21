use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Material {
    pub kind: MaterialKind,
    pub rel_path: String,
    pub duration_us: TimeUs,
    /// Offset of this track's source zero relative to the recording base `t0`.
    pub origin_us: TimeUs,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_rate: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channels: Option<u32>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub has_cursor_baked: bool,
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
}

/// A segment on a media track: a `source` range of `material_id` played at `speed`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    pub id: String,
    pub material_id: String,
    /// `[start, end]` in the material's Source Time.
    pub source: [TimeUs; 2],
    pub speed: f64,
    pub payload: Payload,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub id: String,
    pub kind: TrackKind,
    pub segments: Vec<Segment>,
}

/// Canonical single source of truth stored in `.lumenproj/project.json` (v2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectIr {
    pub schema_version: u32,
    pub project_id: String,
    /// Keyed by material ID; `BTreeMap` keeps serialization deterministic.
    pub materials: BTreeMap<String, Material>,
    pub tracks: Vec<Track>,
}
