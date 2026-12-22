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
