//! Preview stage geometry (slice ④): the single source of truth for
//! letterboxing the 16:9 stage hole and mapping the React-measured slot to
//! physical pixels. The frontend only measures and reports; every sizing
//! decision lives here so golden tests can pin it.

/// Letterboxes the largest `aspect` rectangle into the stage, insetting each
/// axis by `margin` (px, once per axis) and clamping to `min_w`/`min_h`.
/// Both results are floored: the slot div must never be a sub-pixel size.
pub fn fit_stage(
    stage_w: f64,
    stage_h: f64,
    aspect: f64,
    margin: f64,
    min_w: f64,
    min_h: f64,
) -> (f64, f64) {
    let avail_w = (stage_w - margin).max(0.0);
    let avail_h = (stage_h - margin).max(0.0);
    let w = avail_w.min(avail_h * aspect).max(min_w);
    let h = (w / aspect).max(min_h);
    (w.floor(), h.floor())
}

fn card_uv_bounds(canvas: &lumen_ir::Canvas, video_aspect: f32) -> (f32, f32, f32, f32) {
    let cw = canvas.width.max(1) as f32;
    let ch = canvas.height.max(1) as f32;
    let aspect = if video_aspect.is_finite() && video_aspect > 0.0 {
        video_aspect
    } else {
        cw / ch
    };
    let box_x = canvas.padding_ratio * cw;
    let box_y = canvas.padding_ratio * ch;
    let box_w = ((1.0 - 2.0 * canvas.padding_ratio) * cw).max(1.0);
    let box_h = ((1.0 - 2.0 * canvas.padding_ratio) * ch).max(1.0);
    let (w, h) = if aspect >= box_w / box_h {
        (box_w, box_w / aspect)
    } else {
        (box_h * aspect, box_h)
    };
    let origin_x = (box_x + (box_w - w) * 0.5) / cw;
    let origin_y = (box_y + (box_h - h) * 0.5) / ch;
    let size_w = (w / cw).max(1e-4);
    let size_h = (h / ch).max(1e-4);
    (origin_x, origin_y, size_w, size_h)
}

/// Converts a drag rect reported in raw `PreviewSlot` UV coords (`0..=1`) into
/// source-video UV coords by inverting card padding, letterboxing, and zoom.
#[allow(dead_code)]
pub(crate) fn slot_rect_to_source_uv(
    canvas: &lumen_ir::Canvas,
    video_aspect: f32,
    zoom: lumen_ir::EvaluatedZoom,
    rect: [f32; 4],
    is_arrow: bool,
) -> [f32; 4] {
    let (origin_x, origin_y, size_w, size_h) = card_uv_bounds(canvas, video_aspect);
    let scale = zoom.scale.max(1.0);
    let map_pt = |u: f32, v: f32| -> (f32, f32) {
        let cu = (u - origin_x) / size_w;
        let cv = (v - origin_y) / size_h;
        let su = zoom.center_x + (cu - 0.5) / scale;
        let sv = zoom.center_y + (cv - 0.5) / scale;
        (su.clamp(0.0, 1.0), sv.clamp(0.0, 1.0))
    };
    if is_arrow {
        let (x0, y0) = map_pt(rect[0], rect[1]);
        let (x1, y1) = map_pt(rect[2], rect[3]);
        [x0, y0, x1, y1]
    } else {
        let (x0, y0) = map_pt(rect[0], rect[1]);
        let (x1, y1) = map_pt(rect[0] + rect[2], rect[1] + rect[3]);
        let rw = (x1 - x0).max(0.01).min(1.0 - x0);
        let rh = (y1 - y0).max(0.01).min(1.0 - y0);
        [x0, y0, rw, rh]
    }
}

/// Exact inverse of [`slot_rect_to_source_uv`]: projects a source-video UV
/// annotation rect into raw `PreviewSlot` UV coords (`0..=1`) under `zoom`.
#[allow(dead_code)]
pub(crate) fn source_uv_to_slot_rect(
    canvas: &lumen_ir::Canvas,
    video_aspect: f32,
    zoom: lumen_ir::EvaluatedZoom,
    rect: [f32; 4],
    is_arrow: bool,
) -> [f32; 4] {
    let (origin_x, origin_y, size_w, size_h) = card_uv_bounds(canvas, video_aspect);
    let scale = zoom.scale.max(1.0);
    let map_pt = |su: f32, sv: f32| -> (f32, f32) {
        let cu = (su - zoom.center_x) * scale + 0.5;
        let cv = (sv - zoom.center_y) * scale + 0.5;
        (origin_x + cu * size_w, origin_y + cv * size_h)
    };
    if is_arrow {
        let (x0, y0) = map_pt(rect[0], rect[1]);
        let (x1, y1) = map_pt(rect[2], rect[3]);
        [x0, y0, x1, y1]
    } else {
        let (x0, y0) = map_pt(rect[0], rect[1]);
        let (x1, y1) = map_pt(rect[0] + rect[2], rect[1] + rect[3]);
        [x0, y0, (x1 - x0).max(0.005), (y1 - y0).max(0.005)]
    }
}

#[cfg(test)]
mod coord_tests {
    use super::{slot_rect_to_source_uv, source_uv_to_slot_rect};

    fn test_canvas() -> lumen_ir::Canvas {
        lumen_ir::Canvas {
            width: 1920,
            height: 1080,
            fps: 60,
            aspect: "16:9".into(),
            background: lumen_ir::Background {
                kind: lumen_ir::BackgroundKind::Gradient,
                angle_deg: 0,
                stops: vec!["#000".into(), "#000".into()],
            },
            padding_ratio: 0.06,
            corner_radius_px: 16.0,
            shadow_intensity: 0.0,
            framing_mode: None,
        }
    }

    #[test]
    fn inverts_padding_and_active_zoom() {
        let canvas = test_canvas();
        let mapped = slot_rect_to_source_uv(
            &canvas,
            16.0 / 9.0,
            lumen_ir::EvaluatedZoom::IDENTITY,
            [0.06, 0.06, 0.88, 0.88],
            false,
        );
        assert!(mapped[0].abs() < 1e-4 && mapped[1].abs() < 1e-4);
        assert!((mapped[2] - 1.0).abs() < 1e-4 && (mapped[3] - 1.0).abs() < 1e-4);

        let zoomed = slot_rect_to_source_uv(
            &canvas,
            16.0 / 9.0,
            lumen_ir::EvaluatedZoom {
                center_x: 0.5,
                center_y: 0.5,
                scale: 2.0,
            },
            [0.06, 0.06, 0.88, 0.88],
            false,
        );
        assert!((zoomed[0] - 0.25).abs() < 1e-4 && (zoomed[2] - 0.5).abs() < 1e-4);
    }

    #[test]
    fn roundtrips_box_and_arrow_across_zooms() {
        let canvas = test_canvas();
        let cases = [
            (
                lumen_ir::EvaluatedZoom::IDENTITY,
                [0.22, 0.28, 0.31, 0.24],
                false,
            ),
            (
                lumen_ir::EvaluatedZoom {
                    center_x: 0.45,
                    center_y: 0.52,
                    scale: 2.0,
                },
                [0.25, 0.30, 0.28, 0.22],
                false,
            ),
            (
                lumen_ir::EvaluatedZoom {
                    center_x: 0.5,
                    center_y: 0.5,
                    scale: 1.5,
                },
                [0.20, 0.30, 0.72, 0.65],
                true,
            ),
        ];
        for (zoom, slot_rect, is_arrow) in cases {
            let src = slot_rect_to_source_uv(&canvas, 16.0 / 9.0, zoom, slot_rect, is_arrow);
            let back = source_uv_to_slot_rect(&canvas, 16.0 / 9.0, zoom, src, is_arrow);
            for i in 0..4 {
                assert!(
                    (back[i] - slot_rect[i]).abs() < 1e-4,
                    "roundtrip mismatch idx={i}: got={} expected={}",
                    back[i],
                    slot_rect[i]
                );
            }
        }
    }
}

#[cfg(test)]
mod golden {
    use super::fit_stage;

    /// Independent truth source: spike `App.tsx::fit()` semantics
    /// (`w = min(stage_w - margin, (stage_h - margin) * aspect)`, then
    /// `h = w / aspect`, both `Math.floor`d, clamped to minimums) with the
    /// hand-computed values below.
    const ASPECT_16_9: f64 = 16.0 / 9.0;

    #[test]
    fn wide_stage_height_bounds_the_fit() {
        // avail (1248, 788): w = min(1248, 788 × 16/9 = 1400.89) = 1248 → h = 702
        assert_eq!(
            fit_stage(1280.0, 820.0, ASPECT_16_9, 32.0, 160.0, 90.0),
            (1248.0, 702.0)
        );
    }

    #[test]
    fn narrow_stage_width_bounds_the_fit() {
        // avail (568, 788): w = 568 → h = 568 × 9/16 = 319.5 → floor 319
        assert_eq!(
            fit_stage(600.0, 820.0, ASPECT_16_9, 32.0, 160.0, 90.0),
            (568.0, 319.0)
        );
    }

    #[test]
    fn tiny_stage_clamps_to_minimums() {
        // avail (138, 68) → fit w = 120.89 < min 160 → clamp (160, 90)
        assert_eq!(
            fit_stage(170.0, 100.0, ASPECT_16_9, 32.0, 160.0, 90.0),
            (160.0, 90.0)
        );
    }

    #[test]
    fn exact_fit_has_no_letterbox() {
        // 4:3 stage exactly fitting a 4:3 stage with no margin.
        assert_eq!(
            fit_stage(1000.0, 750.0, 4.0 / 3.0, 0.0, 0.0, 0.0),
            (1000.0, 750.0)
        );
    }

    #[test]
    fn degenerate_stage_still_meets_minimums() {
        assert_eq!(
            fit_stage(50.0, 50.0, ASPECT_16_9, 32.0, 160.0, 90.0),
            (160.0, 90.0)
        );
    }
}
