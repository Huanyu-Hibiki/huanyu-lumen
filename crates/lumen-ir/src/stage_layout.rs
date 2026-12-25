//! Unified pure stage layout geometry shared by rendering and preview hit-testing.
//!
//! Single source of truth for main screen card bounds, portrait split-top webcam
//! slot, camera layout degradation, and subtitle safe-area margins across aspect ratios.

use crate::model::{Canvas, FramingMode};

const SPLIT_TOP_HEIGHT_RATIO: f32 = 0.35;

/// Subtitle layout safe area in normalized canvas coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SubtitleSafeArea {
    pub max_width_ratio: f32,
    pub bottom_margin_ratio: f32,
    pub center_x_uv: f32,
}

/// Normalized `[x, y, w, h]` webcam slot in canvas UV space (`0..=1`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WebcamStageSlot {
    pub rect_uv: [f32; 4],
}

/// Resolved stage geometry for one canvas aspect, framing mode, and camera state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StageLayout {
    pub card_origin_uv: [f32; 2],
    pub card_size_uv: [f32; 2],
    pub framing_mode: FramingMode,
    pub split_webcam_rect_uv: Option<[f32; 4]>,
    pub effective_camera_layout: &'static str,
    pub subtitle_safe: SubtitleSafeArea,
}

impl StageLayout {
    /// Returns the split-top webcam slot wrapper when `split_top` is active.
    pub fn split_webcam_slot(&self) -> Option<WebcamStageSlot> {
        self.split_webcam_rect_uv
            .map(|rect_uv| WebcamStageSlot { rect_uv })
    }
}

fn subtitle_safe_area(aspect: &str) -> SubtitleSafeArea {
    match aspect {
        "9:16" => SubtitleSafeArea {
            max_width_ratio: 0.86,
            bottom_margin_ratio: 0.15,
            center_x_uv: 0.5,
        },
        "1:1" => SubtitleSafeArea {
            max_width_ratio: 0.84,
            bottom_margin_ratio: 0.09,
            center_x_uv: 0.5,
        },
        _ => SubtitleSafeArea {
            max_width_ratio: 0.80,
            bottom_margin_ratio: 0.055,
            center_x_uv: 0.5,
        },
    }
}

fn resolve_effective_camera_layout(
    aspect: &str,
    camera_layout: &str,
    has_camera: bool,
) -> &'static str {
    if !has_camera {
        return "hidden";
    }
    match camera_layout {
        "split_top" => {
            if aspect == "9:16" {
                "split_top"
            } else {
                "pip_auto_avoid"
            }
        }
        "pip_auto_avoid" => "pip_auto_avoid",
        "pip_fixed" => "pip_fixed",
        "fullscreen" => "fullscreen",
        _ => "hidden",
    }
}

fn fit_rect_in_box_uv(
    cw: f32,
    ch: f32,
    box_x: f32,
    box_y: f32,
    box_w: f32,
    box_h: f32,
    video_aspect: f32,
) -> ([f32; 2], [f32; 2]) {
    let bw = box_w.max(1.0);
    let bh = box_h.max(1.0);
    let (w, h) = if video_aspect >= bw / bh {
        (bw, bw / video_aspect)
    } else {
        (bh * video_aspect, bh)
    };
    let x = box_x + (bw - w) * 0.5;
    let y = box_y + (bh - h) * 0.5;
    ([x / cw, y / ch], [(w / cw).max(1e-4), (h / ch).max(1e-4)])
}

/// Resolves the canonical card, split-top webcam, and subtitle safe-area geometry.
///
/// For `"16:9"`, card bounds always use exact aspect-fit matching legacy `card_rect_uv`
/// math so existing landscape goldens stay drift-free. In `"9:16"` portrait mode,
/// `"split_top"` allocates the top 35% (`[0.0, 0.0, 1.0, 0.35]`) to the webcam and
/// the bottom 65% to the main screen card; without a camera it degrades to `"hidden"`,
/// and on non-portrait canvases it degrades to `"pip_auto_avoid"`.
pub fn resolve_stage_layout(
    canvas: &Canvas,
    video_aspect: f32,
    camera_layout: &str,
    has_camera: bool,
) -> StageLayout {
    let cw = canvas.width.max(1) as f32;
    let ch = canvas.height.max(1) as f32;
    let safe_video_aspect = if video_aspect.is_finite() && video_aspect > 0.0 {
        video_aspect
    } else {
        cw / ch
    };
    let pad = if canvas.padding_ratio.is_finite() {
        canvas.padding_ratio.clamp(0.0, 0.45)
    } else {
        0.0
    };
    let effective_camera_layout =
        resolve_effective_camera_layout(&canvas.aspect, camera_layout, has_camera);
    let framing_mode = if canvas.aspect == "16:9" {
        FramingMode::FitCard
    } else {
        canvas.effective_framing_mode()
    };

    let (card_origin_uv, card_size_uv, split_webcam_rect_uv) =
        if effective_camera_layout == "split_top" {
            let pane_y = SPLIT_TOP_HEIGHT_RATIO * ch;
            let pane_h = (1.0 - SPLIT_TOP_HEIGHT_RATIO) * ch;
            let (origin, size) = match framing_mode {
                FramingMode::SmartCrop => (
                    [0.0, SPLIT_TOP_HEIGHT_RATIO],
                    [1.0, 1.0 - SPLIT_TOP_HEIGHT_RATIO],
                ),
                FramingMode::FitCard => {
                    fit_rect_in_box_uv(cw, ch, 0.0, pane_y, cw, pane_h, safe_video_aspect)
                }
            };
            (origin, size, Some([0.0, 0.0, 1.0, SPLIT_TOP_HEIGHT_RATIO]))
        } else {
            let box_x = pad * cw;
            let box_y = pad * ch;
            let box_w = (1.0 - 2.0 * pad) * cw;
            let box_h = (1.0 - 2.0 * pad) * ch;
            let (origin, size) = match framing_mode {
                FramingMode::FitCard => {
                    fit_rect_in_box_uv(cw, ch, box_x, box_y, box_w, box_h, safe_video_aspect)
                }
                FramingMode::SmartCrop => (
                    [pad, pad],
                    [(1.0 - 2.0 * pad).max(1e-4), (1.0 - 2.0 * pad).max(1e-4)],
                ),
            };
            (origin, size, None)
        };

    StageLayout {
        card_origin_uv,
        card_size_uv,
        framing_mode,
        split_webcam_rect_uv,
        effective_camera_layout,
        subtitle_safe: subtitle_safe_area(&canvas.aspect),
    }
}
