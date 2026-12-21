//! Semantic smart-framing planner (architecture §7.1, decision T8). Pure: the OS probe
//! and the frame-diff ratio are inputs, so every degradation layer is testable offline.

use serde::{Deserialize, Serialize};

use crate::model::{Segment, SegmentAnchor};
use crate::payload::{Payload, ZoomOrigin};
use crate::time::TimeUs;

/// Normalized rect `[x, y, w, h]` in screen fractions.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct NormRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl NormRect {
    pub fn area(self) -> f32 {
        self.w * self.h
    }
}

/// A click on the recorded screen, in Source Time with normalized coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ClickSample {
    pub source_us: TimeUs,
    pub u: f32,
    pub v: f32,
}

/// One lightweight point-probe outcome (`SemanticProbe` seam, injected by the caller).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct ProbeResult {
    pub element_rect: Option<NormRect>,
    /// Nearest semantic container, used to lift small controls one level.
    pub container_rect: Option<NormRect>,
    pub window_rect: Option<NormRect>,
}

/// Upstream signals for the L3 suppression guard.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct FrameState {
    pub window_changed: bool,
    /// Pixel change ratio within the last 300ms, computed by the decode/capture layer.
    pub frame_diff_ratio: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ZoomLayer {
    SemanticControl,
    ClickFallback,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum ZoomPlan {
    /// L3: page switch or window change; stay at 1.0x.
    Suppress,
    /// A `user_manual` cue already covers this moment; never overwrite it.
    LockedByManual,
    Cue {
        rect: NormRect,
        scale: f32,
        source: [TimeUs; 2],
        easing_in_us: TimeUs,
        easing_out_us: TimeUs,
        layer: ZoomLayer,
    },
}

pub const LEAD_IN_US: i64 = 300_000;
pub const DWELL_US: i64 = 1_500_000;
pub const PAGE_SWITCH_DIFF: f32 = 0.55;
pub const SMALL_CONTROL_WIDTH: f32 = 0.15;
pub const MAX_COVERAGE: f32 = 0.55;
pub const SAFE_MARGIN: f32 = 0.12;
pub const FALLBACK_SCALE: f32 = 1.45;
pub const SCALE_MIN: f32 = 1.15;
pub const SCALE_MAX: f32 = 2.2;
pub const VIEWPORT_FILL: f32 = 0.85;
/// An element covering this fraction of its window is "the whole window, nothing finer".
pub const WINDOW_ONLY_COVERAGE: f32 = 0.9;
pub const EASING_IN_US: i64 = 300_000;
pub const EASING_OUT_US: i64 = 300_000;

/// Picture-in-picture corners, checked in preference order for auto-avoidance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PipCorner {
    BottomRight,
    BottomLeft,
    TopRight,
    TopLeft,
}

pub const PIP_CORNERS: [PipCorner; 4] = [
    PipCorner::BottomRight,
    PipCorner::BottomLeft,
    PipCorner::TopRight,
    PipCorner::TopLeft,
];

/// Geometry the webcam layout depends on (from the camera segment payload).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PipLayout {
    /// PiP side as a fraction of the shorter canvas side, normalized to screen height here.
    pub size: f32,
    pub margin: f32,
    /// Top of the subtitle safe area as a screen fraction; PiP avoids `[bottom, 1.0]`.
    pub subtitle_safe_bottom: f32,
}

/// Obstruction must persist this long before the PiP relocates (decision T-webcam: 400ms).
pub const WEBCAM_DWELL_HYSTERESIS_US: i64 = 400_000;
const FOCUS_WEIGHT: f32 = 10.0;
const SUBTITLE_WEIGHT: f32 = 2.0;

impl PipLayout {
    pub fn corner_rect(&self, corner: PipCorner) -> NormRect {
        let (size, margin) = (self.size, self.margin);
        let (x, y) = match corner {
            PipCorner::BottomRight => (1.0 - margin - size, 1.0 - margin - size),
            PipCorner::BottomLeft => (margin, 1.0 - margin - size),
            PipCorner::TopRight => (1.0 - margin - size, margin),
            PipCorner::TopLeft => (margin, margin),
        };
        NormRect {
            x,
            y,
            w: size,
            h: size,
        }
    }
}

/// Chooses the webcam corner for `pip_auto_avoid` with hysteresis: the PiP stays put
/// until the current corner has been obstructed by `focus_rect` for at least
/// [`WEBCAM_DWELL_HYSTERESIS_US`], then moves to the corner minimizing
/// `10 * overlap(focus) + 2 * overlap(subtitle band)`, preferring earlier corners on ties.
pub fn solve_webcam_corner(
    focus_rect: NormRect,
    layout: &PipLayout,
    current: PipCorner,
    obstruction_dwell_us: TimeUs,
) -> PipCorner {
    let obstructed = overlap_area(layout.corner_rect(current), focus_rect) > 1e-4;
    if !obstructed || obstruction_dwell_us.0 < WEBCAM_DWELL_HYSTERESIS_US {
        return current;
    }
    let band_top = layout.subtitle_safe_bottom.clamp(0.0, 1.0);
    let subtitle_band = NormRect {
        x: 0.10,
        y: band_top,
        w: 0.80,
        h: 1.0 - band_top,
    };
    PIP_CORNERS
        .iter()
        .copied()
        .enumerate()
        .map(|(idx, corner)| {
            let r = layout.corner_rect(corner);
            let score = FOCUS_WEIGHT * overlap_area(r, focus_rect)
                + SUBTITLE_WEIGHT * overlap_area(r, subtitle_band)
                + idx as f32 * 0.001;
            (score, corner)
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, corner)| corner)
        .unwrap_or(current)
}

/// Intersection area of two normalized rects (0 when disjoint).
fn overlap_area(a: NormRect, b: NormRect) -> f32 {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = (a.x + a.w).min(b.x + b.w);
    let y1 = (a.y + a.h).min(b.y + b.h);
    if x1 > x0 && y1 > y0 {
        (x1 - x0) * (y1 - y0)
    } else {
        0.0
    }
}

/// Plans the zoom cue for one click on `material_id`.
///
/// Order of decisions: L3 suppression (window change / page switch) → manual lock →
/// L1 semantic control (with small-control container lift) → L2 click-centered fallback.
pub fn compute_semantic_zoom(
    click: ClickSample,
    material_id: &str,
    probe: &ProbeResult,
    frame: &FrameState,
    zoom_track: &[Segment],
) -> ZoomPlan {
    if frame.window_changed || frame.frame_diff_ratio > PAGE_SWITCH_DIFF {
        return ZoomPlan::Suppress;
    }
    let source = [
        TimeUs((click.source_us.0 - LEAD_IN_US).max(0)),
        TimeUs(click.source_us.0 + DWELL_US),
    ];
    if is_locked_by_manual(zoom_track, material_id, source) {
        return ZoomPlan::LockedByManual;
    }
    let (rect, layer) = match semantic_base(probe) {
        Some(base) => (expand(base, SAFE_MARGIN), ZoomLayer::SemanticControl),
        None => (
            centered(click.u, click.v, VIEWPORT_FILL / FALLBACK_SCALE),
            ZoomLayer::ClickFallback,
        ),
    };
    let scale = match layer {
        ZoomLayer::SemanticControl => {
            (VIEWPORT_FILL / rect.w.max(rect.h)).clamp(SCALE_MIN, SCALE_MAX)
        }
        ZoomLayer::ClickFallback => FALLBACK_SCALE,
    };
    ZoomPlan::Cue {
        rect,
        scale,
        source,
        easing_in_us: TimeUs(EASING_IN_US),
        easing_out_us: TimeUs(EASING_OUT_US),
        layer,
    }
}

/// True when a `user_manual` cue on `material_id` overlaps `source` (half-open ranges,
/// so touching endpoints do not count as overlap).
fn is_locked_by_manual(zoom_track: &[Segment], material_id: &str, source: [TimeUs; 2]) -> bool {
    zoom_track
        .iter()
        .any(|seg| match (&seg.anchor, &seg.payload) {
            (
                SegmentAnchor::Derived { anchor },
                Payload::Zoom {
                    origin: ZoomOrigin::UserManual,
                    ..
                },
            ) => {
                anchor.material_id == material_id
                    && anchor.source[0] < source[1]
                    && anchor.source[1] > source[0]
            }
            _ => false,
        })
}

/// L1: the block worth framing, or `None` when only L2 can serve this click.
fn semantic_base(probe: &ProbeResult) -> Option<NormRect> {
    let element = probe.element_rect?;
    if let Some(window) = probe.window_rect {
        if window.area() > 0.0 && element.area() / window.area() >= WINDOW_ONLY_COVERAGE {
            return None;
        }
    }
    if element.area() > MAX_COVERAGE {
        return None;
    }
    if element.w < SMALL_CONTROL_WIDTH {
        if let Some(container) = probe.container_rect {
            if container.area() <= MAX_COVERAGE {
                return Some(container);
            }
        }
    }
    Some(element)
}

/// Grows `r` by `margin` of its size on every side, clamped to the screen.
fn expand(r: NormRect, margin: f32) -> NormRect {
    let (dx, dy) = (r.w * margin, r.h * margin);
    let x0 = (r.x - dx).clamp(0.0, 1.0);
    let y0 = (r.y - dy).clamp(0.0, 1.0);
    let x1 = (r.x + r.w + dx).clamp(0.0, 1.0);
    let y1 = (r.y + r.h + dy).clamp(0.0, 1.0);
    NormRect {
        x: x0,
        y: y0,
        w: x1 - x0,
        h: y1 - y0,
    }
}

/// L2: a square of side `size` centered on `(u, v)`, shifted back inside the screen.
fn centered(u: f32, v: f32, size: f32) -> NormRect {
    let max_origin = (1.0 - size).max(0.0);
    NormRect {
        x: (u - size / 2.0).clamp(0.0, max_origin),
        y: (v - size / 2.0).clamp(0.0, max_origin),
        w: size,
        h: size,
    }
}
