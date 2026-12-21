//! Webcam auto-avoidance with 400ms hysteresis (architecture §7.1). PiP geometry is the
//! golden camera payload (size 0.20, margin 0.03). Expected corners are hand-derived from
//! the published scoring: `10 * overlap(focus) + 2 * overlap(subtitle band)`, ties resolved
//! in the order BottomRight, BottomLeft, TopRight, TopLeft.

use lumen_ir::{
    NormRect, PipCorner, PipLayout, TimeUs, WEBCAM_DWELL_HYSTERESIS_US, solve_webcam_corner,
};

fn rect(x: f32, y: f32, w: f32, h: f32) -> NormRect {
    NormRect { x, y, w, h }
}

/// Golden camera payload; subtitle occupies the bottom 14% of the screen.
fn layout() -> PipLayout {
    PipLayout {
        size: 0.20,
        margin: 0.03,
        subtitle_safe_bottom: 0.86,
    }
}

#[test]
fn pip_stays_until_obstructed_for_the_full_dwell() {
    // Focus sits exactly on the bottom-right PiP: x in [0.74, 0.96], y in [0.70, 0.90].
    let on_bottom_right = rect(0.74, 0.70, 0.22, 0.20);
    assert_eq!(
        solve_webcam_corner(
            on_bottom_right,
            &layout(),
            PipCorner::BottomRight,
            TimeUs(150_000)
        ),
        PipCorner::BottomRight,
        "brief overlap must not move the PiP"
    );
    assert_eq!(
        solve_webcam_corner(
            on_bottom_right,
            &layout(),
            PipCorner::BottomRight,
            TimeUs(399_999)
        ),
        PipCorner::BottomRight
    );
    let moved = solve_webcam_corner(
        on_bottom_right,
        &layout(),
        PipCorner::BottomRight,
        TimeUs(WEBCAM_DWELL_HYSTERESIS_US),
    );
    assert_ne!(
        moved,
        PipCorner::BottomRight,
        "sustained obstruction must relocate"
    );
}

#[test]
fn unobstructed_pip_never_moves() {
    let center_focus = rect(0.30, 0.30, 0.40, 0.30);
    for corner in lumen_ir::PIP_CORNERS {
        assert_eq!(
            solve_webcam_corner(center_focus, &layout(), corner, TimeUs(10_000_000)),
            corner
        );
    }
}

#[test]
fn relocates_to_the_least_obstructed_corner_with_bottom_right_preferred() {
    // No subtitle band in this layout, so with the focus covering only the top-left PiP the
    // other three corners all score exactly 0: the tie resolves to BottomRight.
    let no_subtitles = PipLayout {
        size: 0.20,
        margin: 0.03,
        subtitle_safe_bottom: 1.0,
    };
    let top_left_focus = rect(0.00, 0.00, 0.30, 0.30);
    assert_eq!(
        solve_webcam_corner(
            top_left_focus,
            &no_subtitles,
            PipCorner::TopLeft,
            TimeUs(500_000)
        ),
        PipCorner::BottomRight
    );
    // With a subtitle band, the two bottom corners are penalized (0.13 * 0.11 * 2 = 0.0286)
    // and the free TopRight (0.002) wins instead.
    assert_eq!(
        solve_webcam_corner(
            top_left_focus,
            &layout(),
            PipCorner::TopLeft,
            TimeUs(500_000)
        ),
        PipCorner::TopRight
    );
}

#[test]
fn subtitle_band_penalty_pushes_the_pip_up_when_the_bottom_is_obstructed() {
    // Focus covers the whole bottom strip: both bottom corners overlap by 0.20 * 0.20 = 0.04
    // => 0.4 each. TopRight and TopLeft are free; TopRight wins the tie-break.
    let bottom_strip = rect(0.00, 0.70, 1.00, 0.30);
    assert_eq!(
        solve_webcam_corner(
            bottom_strip,
            &layout(),
            PipCorner::BottomLeft,
            TimeUs(500_000)
        ),
        PipCorner::TopRight
    );

    // Focus covers only the top-right PiP. Bottom corners are free of the focus but each
    // overlaps the subtitle band by 0.13 * 0.11 = 0.0143 => 0.0286; TopLeft scores 0.
    let top_right_focus = rect(0.74, 0.03, 0.22, 0.20);
    assert_eq!(
        solve_webcam_corner(
            top_right_focus,
            &layout(),
            PipCorner::TopRight,
            TimeUs(500_000)
        ),
        PipCorner::TopLeft
    );
}
