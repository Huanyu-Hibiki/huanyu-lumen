//! Pure `smart_crop` focus tracker and viewport UV mapping (`lumen-ir` v0.2).
//!
//! Resolves the active source-space crop window for both `FitCard` (bit-identical to
//! v0.1 [`eval_zoom`]) and `SmartCrop` (aspect-preserving cover scaling, central 50%
//! cursor deadzone, bounded pan velocity, L3 300 ms window-change suppression, and
//! non-clipping `UserManual` > `SemanticAuto` zoom cue blending).

use crate::cursor_track::CursorTrack;
use crate::eval::{EvaluatedZoom, eval_zoom};
use crate::model::{Canvas, FramingMode, ProjectIr, SegmentAnchor, TrackKind};
use crate::payload::{Payload, ZoomOrigin};
use crate::reframe_sampler::IdleTrajectory;
use crate::stage_layout::StageLayout;
use crate::time::TimeUs;

const DEFAULT_VIDEO_ASPECT: f32 = 16.0 / 9.0;
const MAX_PAN_UV_PER_SEC: f32 = 1.2;
pub(crate) const WINDOW_CHANGE_GUARD_US: i64 = 300_000;
const DEADZONE_HALF_FRACTION: f32 = 0.25;

/// Normalized source-space viewport crop with independent per-axis cover scales.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewportCrop {
    pub center_x: f32,
    pub center_y: f32,
    pub scale_x: f32,
    pub scale_y: f32,
}

impl Default for ViewportCrop {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl ViewportCrop {
    pub const IDENTITY: Self = Self {
        center_x: 0.5,
        center_y: 0.5,
        scale_x: 1.0,
        scale_y: 1.0,
    };

    /// Sanitizes non-finite inputs, enforces `scale >= 1.0`, and clamps center so the
    /// visible crop `[cx - 0.5/sx, cx + 0.5/sx] x [cy - 0.5/sy, cy + 0.5/sy]` lies
    /// strictly within `[0.0, 1.0]`.
    pub fn clamp_bounds(center_x: f32, center_y: f32, scale_x: f32, scale_y: f32) -> Self {
        let sx = finite_or(scale_x, 1.0).max(1.0);
        let sy = finite_or(scale_y, 1.0).max(1.0);
        Self {
            center_x: clamp_axis_center(finite_or(center_x, 0.5), 0.5 / sx),
            center_y: clamp_axis_center(finite_or(center_y, 0.5), 0.5 / sy),
            scale_x: sx,
            scale_y: sy,
        }
    }

    /// Maps card UV coordinates into normalized source video UV coordinates.
    pub fn card_uv_to_source_uv(self, cu: f32, cv: f32) -> (f32, f32) {
        (
            self.center_x + (cu - 0.5) / self.scale_x.max(1e-4),
            self.center_y + (cv - 0.5) / self.scale_y.max(1e-4),
        )
    }

    /// Maps normalized source video UV coordinates into card UV coordinates.
    pub fn source_uv_to_card_uv(self, su: f32, sv: f32) -> (f32, f32) {
        (
            (su - self.center_x) * self.scale_x.max(1e-4) + 0.5,
            (sv - self.center_y) * self.scale_y.max(1e-4) + 0.5,
        )
    }

    /// Projects an [`EvaluatedZoom`] through the stage framing mode.
    ///
    /// `FitCard` preserves `zoom` verbatim for bit-identical v0.1 parity; `SmartCrop`
    /// applies aspect-preserving cover scaling so `scale_x / scale_y == video_aspect / card_aspect`.
    pub fn from_zoom_and_layout(
        zoom: EvaluatedZoom,
        canvas: &Canvas,
        video_aspect: f32,
        stage: &StageLayout,
    ) -> Self {
        if stage.framing_mode == FramingMode::FitCard {
            let s = zoom.scale.max(1.0);
            return Self {
                center_x: zoom.center_x,
                center_y: zoom.center_y,
                scale_x: s,
                scale_y: s,
            };
        }
        let (base_sx, base_sy) = cover_base_scale(canvas, video_aspect, stage);
        let z = finite_or(zoom.scale, 1.0).max(1.0);
        let (sx, sy) = safe_scaled_axes(base_sx, base_sy, z);
        Self::clamp_bounds(zoom.center_x, zoom.center_y, sx, sy)
    }
}

fn finite_or(v: f32, fallback: f32) -> f32 {
    if v.is_finite() { v } else { fallback }
}

fn clamp_axis_center(value: f32, half: f32) -> f32 {
    let mut max_c = (1.0 - half).max(half);
    // Avoid a 1-ULP overshoot above 1.0 when computing `max_c + half` in f32.
    if max_c + half > 1.0 && max_c > 0.5 {
        max_c = f32::from_bits(max_c.to_bits() - 1);
    }
    value.clamp(half, max_c)
}

fn cover_base_scale(canvas: &Canvas, video_aspect: f32, stage: &StageLayout) -> (f32, f32) {
    let card_w =
        (finite_or(stage.card_size_uv[0], 1.0).max(1e-4) * canvas.width.max(1) as f32).max(1e-4);
    let card_h =
        (finite_or(stage.card_size_uv[1], 1.0).max(1e-4) * canvas.height.max(1) as f32).max(1e-4);
    let card_aspect = (card_w / card_h).max(1e-4);
    let vid_aspect = if video_aspect.is_finite() && video_aspect > 0.0 {
        video_aspect
    } else {
        DEFAULT_VIDEO_ASPECT
    };
    if vid_aspect >= card_aspect {
        (vid_aspect / card_aspect, 1.0)
    } else {
        (1.0, card_aspect / vid_aspect)
    }
}

fn safe_scaled_axes(base_sx: f32, base_sy: f32, zoom_mult: f32) -> (f32, f32) {
    let (sx, sy) = (base_sx * zoom_mult, base_sy * zoom_mult);
    if sx.is_finite() && sy.is_finite() {
        (sx, sy)
    } else {
        (base_sx, base_sy)
    }
}

fn smoothstep(u: f32) -> f32 {
    let t = u.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn deadzone_axis_target(cur: f32, cursor: f32, dz: f32, half: f32) -> f32 {
    let raw = if cursor > cur + dz {
        cursor - dz
    } else if cursor < cur - dz {
        cursor + dz
    } else {
        cur
    };
    clamp_axis_center(raw, half)
}

pub(crate) fn step_toward_deadzone(
    cur: (f32, f32),
    cursor: (f32, f32),
    base_sx: f32,
    base_sy: f32,
    active_dt_us: i64,
) -> (f32, f32) {
    if active_dt_us <= 0 {
        return cur;
    }
    let (half_x, half_y) = (0.5 / base_sx, 0.5 / base_sy);
    let tx = deadzone_axis_target(cur.0, cursor.0, DEADZONE_HALF_FRACTION / base_sx, half_x);
    let ty = deadzone_axis_target(cur.1, cursor.1, DEADZONE_HALF_FRACTION / base_sy, half_y);
    let (dx, dy) = (tx - cur.0, ty - cur.1);
    if dx == 0.0 && dy == 0.0 {
        return cur;
    }
    let max_step = MAX_PAN_UV_PER_SEC * (active_dt_us as f64 / 1_000_000.0) as f32;
    let dist = (dx * dx + dy * dy).sqrt();
    let (nx, ny) = if dist <= max_step {
        (tx, ty)
    } else {
        let ratio = max_step / dist;
        (cur.0 + dx * ratio, cur.1 + dy * ratio)
    };
    (clamp_axis_center(nx, half_x), clamp_axis_center(ny, half_y))
}

struct ActiveZoomCue {
    is_manual: bool,
    source: [TimeUs; 2],
    rect: [f32; 4],
    scale: f32,
    ease_in: TimeUs,
    ease_out: TimeUs,
}

fn select_active_zoom_cue(
    ir: &ProjectIr,
    material_id: &str,
    source_us: TimeUs,
) -> Option<ActiveZoomCue> {
    let mut best: Option<ActiveZoomCue> = None;
    for seg in &ir.track(TrackKind::Zoom)?.segments {
        let (
            SegmentAnchor::Derived { anchor },
            Payload::Zoom {
                rect,
                scale,
                easing_in_us,
                easing_out_us,
                origin,
            },
        ) = (&seg.anchor, &seg.payload)
        else {
            continue;
        };
        if anchor.material_id != material_id
            || source_us.0 < anchor.source[0].0
            || source_us.0 > anchor.source[1].0
        {
            continue;
        }
        let is_manual = *origin == ZoomOrigin::UserManual;
        if best
            .as_ref()
            .is_none_or(|prev| is_manual || !prev.is_manual)
        {
            best = Some(ActiveZoomCue {
                is_manual,
                source: anchor.source,
                rect: *rect,
                scale: *scale,
                ease_in: *easing_in_us,
                ease_out: *easing_out_us,
            });
        }
    }
    best
}

fn cue_alpha(cue: &ActiveZoomCue, source_us: TimeUs) -> f32 {
    let span = cue.source[1].0.saturating_sub(cue.source[0].0);
    let in_eff = cue.ease_in.0.max(0).min(span / 2);
    let out_eff = cue.ease_out.0.max(0).min(span - in_eff);
    let elapsed = source_us.0.saturating_sub(cue.source[0].0);
    let remaining = cue.source[1].0.saturating_sub(source_us.0);
    if in_eff > 0 && elapsed < in_eff {
        smoothstep(elapsed as f32 / in_eff as f32)
    } else if out_eff > 0 && remaining < out_eff {
        smoothstep(remaining as f32 / out_eff as f32)
    } else {
        1.0
    }
}

/// Precomputed `O(N)` cursor trajectory sampler enabling `O(log N)` per-frame
/// [`ViewportCrop`] evaluation without re-simulating `cursor_track.moves()`.
#[derive(Debug, Clone)]
pub struct ReframeSampler {
    framing_mode: FramingMode,
    screen_origin_us: i64,
    base_sx: f32,
    base_sy: f32,
    trajectory: IdleTrajectory,
}

impl ReframeSampler {
    /// Builds the sampler in one `O(N)` pass over `cursor_track.moves()`.
    pub fn new(
        ir: &ProjectIr,
        cursor_track: &CursorTrack,
        material_id: &str,
        video_aspect: f32,
        stage: &StageLayout,
    ) -> Self {
        if stage.framing_mode == FramingMode::FitCard {
            return Self {
                framing_mode: FramingMode::FitCard,
                screen_origin_us: 0,
                base_sx: 1.0,
                base_sy: 1.0,
                trajectory: IdleTrajectory::default(),
            };
        }
        let (base_sx, base_sy) = cover_base_scale(&ir.canvas, video_aspect, stage);
        let screen_origin_us = ir.materials.get(material_id).map_or(0, |m| m.origin_us.0);
        let trajectory = IdleTrajectory::build(cursor_track, base_sx, base_sy);
        Self {
            framing_mode: stage.framing_mode,
            screen_origin_us,
            base_sx,
            base_sy,
            trajectory,
        }
    }

    /// Evaluates the reframed viewport crop for `material_id` at `source_us` in `O(log N)`.
    pub fn eval(&self, ir: &ProjectIr, material_id: &str, source_us: TimeUs) -> ViewportCrop {
        if self.framing_mode == FramingMode::FitCard {
            let z = eval_zoom(ir, material_id, source_us);
            let s = z.scale.max(1.0);
            return ViewportCrop {
                center_x: z.center_x,
                center_y: z.center_y,
                scale_x: s,
                scale_y: s,
            };
        }
        let recording_us = source_us.0.saturating_add(self.screen_origin_us);
        let (idle_x, idle_y) = self
            .trajectory
            .eval(recording_us, self.base_sx, self.base_sy);
        let Some(cue) = select_active_zoom_cue(ir, material_id, source_us) else {
            return ViewportCrop::clamp_bounds(idle_x, idle_y, self.base_sx, self.base_sy);
        };
        let span = cue.source[1].0.saturating_sub(cue.source[0].0);
        if span <= 0 || !cue.scale.is_finite() || cue.scale <= 1.0 {
            return ViewportCrop::clamp_bounds(idle_x, idle_y, self.base_sx, self.base_sy);
        }

        let alpha = cue_alpha(&cue, source_us);
        let (rx, ry) = (finite_or(cue.rect[0], 0.5), finite_or(cue.rect[1], 0.5));
        let rw = finite_or(cue.rect[2], 0.0).clamp(0.0, 1.0);
        let rh = finite_or(cue.rect[3], 0.0).clamp(0.0, 1.0);
        let fit_x = if rw > 1e-4 {
            1.0 / (self.base_sx * rw)
        } else {
            f32::INFINITY
        };
        let fit_y = if rh > 1e-4 {
            1.0 / (self.base_sy * rh)
        } else {
            f32::INFINITY
        };
        let target_scale = cue.scale.min(fit_x.min(fit_y).max(1.0)).max(1.0);
        let (scale_x, scale_y) = safe_scaled_axes(
            self.base_sx,
            self.base_sy,
            1.0 + (target_scale - 1.0) * alpha,
        );
        let target_cx = clamp_axis_center(rx + rw * 0.5, 0.5 / scale_x);
        let target_cy = clamp_axis_center(ry + rh * 0.5, 0.5 / scale_y);
        ViewportCrop::clamp_bounds(
            idle_x + (target_cx - idle_x) * alpha,
            idle_y + (target_cy - idle_y) * alpha,
            scale_x,
            scale_y,
        )
    }
}

/// Evaluates the pure reframed viewport crop for `material_id` at `source_us`.
///
/// `FitCard` delegates directly to [`eval_zoom`] for zero v0.1 drift. `SmartCrop`
/// combines an aspect-preserving cover scale, causal deadzone cursor tracking guarded
/// by L3 window changes (300 ms), and non-clipping `UserManual` > `SemanticAuto` zoom cues.
pub fn eval_reframe_viewport(
    ir: &ProjectIr,
    cursor_track: &CursorTrack,
    material_id: &str,
    source_us: TimeUs,
    video_aspect: f32,
    stage: &StageLayout,
) -> ViewportCrop {
    ReframeSampler::new(ir, cursor_track, material_id, video_aspect, stage).eval(
        ir,
        material_id,
        source_us,
    )
}
