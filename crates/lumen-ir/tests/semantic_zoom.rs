//! Three-layer semantic zoom planner (architecture §7.1, decision T8). Every expected
//! number below is taken from the spec constants (55% / 15% / 12% / 1.15–2.2x / 1.45x /
//! 300ms / 1.5s) and hand-derived, never recomputed with the planner's own formula.

mod common;

use common::zoom_cue;
use lumen_ir::{
    ClickSample, FrameState, NormRect, ProbeResult, TimeUs, ZoomLayer, ZoomOrigin, ZoomPlan,
    compute_semantic_zoom,
};

fn rect(x: f32, y: f32, w: f32, h: f32) -> NormRect {
    NormRect { x, y, w, h }
}

fn click_at(us: i64, u: f32, v: f32) -> ClickSample {
    ClickSample {
        source_us: TimeUs(us),
        u,
        v,
    }
}

fn calm() -> FrameState {
    FrameState {
        window_changed: false,
        frame_diff_ratio: 0.02,
    }
}

fn probe(
    element: Option<NormRect>,
    container: Option<NormRect>,
    window: Option<NormRect>,
) -> ProbeResult {
    ProbeResult {
        element_rect: element,
        container_rect: container,
        window_rect: window,
    }
}

fn close(actual: f32, expected: f32) -> bool {
    (actual - expected).abs() <= 1e-4
}

fn cue(plan: ZoomPlan) -> (NormRect, f32, [i64; 2], ZoomLayer) {
    match plan {
        ZoomPlan::Cue {
            rect,
            scale,
            source,
            layer,
            ..
        } => (rect, scale, [source[0].0, source[1].0], layer),
        other => panic!("expected a cue, got {other:?}"),
    }
}

#[test]
fn layer3_suppresses_on_window_change_or_page_switch() {
    let click = click_at(4_000_000, 0.5, 0.5);
    let good = probe(Some(rect(0.4, 0.4, 0.2, 0.2)), None, None);
    assert_eq!(
        compute_semantic_zoom(
            click,
            "m_screen",
            &good,
            &FrameState {
                window_changed: true,
                frame_diff_ratio: 0.0
            },
            &[]
        ),
        ZoomPlan::Suppress
    );
    assert_eq!(
        compute_semantic_zoom(
            click,
            "m_screen",
            &good,
            &FrameState {
                window_changed: false,
                frame_diff_ratio: 0.56
            },
            &[]
        ),
        ZoomPlan::Suppress
    );
    // Exactly at the threshold is not a page switch.
    assert!(matches!(
        compute_semantic_zoom(
            click,
            "m_screen",
            &good,
            &FrameState {
                window_changed: false,
                frame_diff_ratio: 0.55
            },
            &[]
        ),
        ZoomPlan::Cue { .. }
    ));
}

#[test]
fn layer1_frames_a_control_with_twelve_percent_margin_and_clamps_scale() {
    // 20%-wide control (>= 15%, no container lift). Padded by 12% on each side:
    // x = 0.50 - 0.024 = 0.476, w = 0.20 + 0.048 = 0.248; same for y/h.
    // Fill scale would be 0.85 / 0.248 = 3.43 => clamped to 2.2.
    let plan = compute_semantic_zoom(
        click_at(4_000_000, 0.60, 0.20),
        "m_screen",
        &probe(Some(rect(0.50, 0.10, 0.20, 0.20)), None, None),
        &calm(),
        &[],
    );
    let (r, scale, source, layer) = cue(plan);
    assert_eq!(layer, ZoomLayer::SemanticControl);
    assert!(
        close(r.x, 0.476) && close(r.y, 0.076) && close(r.w, 0.248) && close(r.h, 0.248),
        "{r:?}"
    );
    assert!(close(scale, 2.2));
    // Lead-in 300ms before the click, dwell 1.5s after it.
    assert_eq!(source, [3_700_000, 5_500_000]);
}

#[test]
fn layer1_lifts_a_small_control_to_its_container() {
    // 6%-wide button (< 15%) inside a 40% x 30% card (12% area <= 55%).
    // Card padded by 12%: x = 0.50 - 0.048 = 0.452, w = 0.40 + 0.096 = 0.496,
    // y = 0.10 - 0.036 = 0.064, h = 0.30 + 0.072 = 0.372. Scale = 0.85 / 0.496 = 1.7137.
    let plan = compute_semantic_zoom(
        click_at(4_000_000, 0.73, 0.22),
        "m_screen",
        &probe(
            Some(rect(0.70, 0.20, 0.06, 0.04)),
            Some(rect(0.50, 0.10, 0.40, 0.30)),
            None,
        ),
        &calm(),
        &[],
    );
    let (r, scale, _, layer) = cue(plan);
    assert_eq!(layer, ZoomLayer::SemanticControl);
    assert!(
        close(r.x, 0.452) && close(r.w, 0.496) && close(r.y, 0.064) && close(r.h, 0.372),
        "{r:?}"
    );
    assert!((scale - 0.85_f32 / 0.496).abs() < 1e-4, "scale {scale}");

    // Container too large (> 55% area): no lift, the control itself is framed.
    let plan = compute_semantic_zoom(
        click_at(4_000_000, 0.73, 0.22),
        "m_screen",
        &probe(
            Some(rect(0.70, 0.20, 0.06, 0.04)),
            Some(rect(0.0, 0.0, 0.80, 0.80)),
            None,
        ),
        &calm(),
        &[],
    );
    let (r, _, _, layer) = cue(plan);
    assert_eq!(layer, ZoomLayer::SemanticControl);
    assert!(
        close(r.x, 0.70 - 0.0072) && close(r.w, 0.06 + 0.0144),
        "{r:?}"
    );
}

#[test]
fn layer2_falls_back_to_click_centered_when_control_is_missing_or_too_large() {
    // Missing control.
    let plan = compute_semantic_zoom(
        click_at(4_000_000, 0.50, 0.50),
        "m_screen",
        &probe(None, None, Some(rect(0.0, 0.0, 1.0, 1.0))),
        &calm(),
        &[],
    );
    let (r, scale, _, layer) = cue(plan);
    assert_eq!(layer, ZoomLayer::ClickFallback);
    assert!(close(scale, 1.45));
    // Centered on the click: 0.85 / 1.45 = 0.5862 wide and tall, so 0.2931 each side.
    assert!(
        close(r.x, 0.5 - 0.85 / 1.45 / 2.0) && close(r.y, 0.5 - 0.85 / 1.45 / 2.0),
        "{r:?}"
    );
    assert!(close(r.w, 0.85 / 1.45) && close(r.h, 0.85 / 1.45), "{r:?}");

    // Near the screen edge the fallback rect is shifted back inside [0, 1].
    let plan = compute_semantic_zoom(
        click_at(4_000_000, 0.98, 0.02),
        "m_screen",
        &probe(None, None, None),
        &calm(),
        &[],
    );
    let (r, _, _, _) = cue(plan);
    assert!(
        r.x >= 0.0 && r.y >= 0.0 && r.x + r.w <= 1.0 + 1e-4 && r.y + r.h <= 1.0 + 1e-4,
        "{r:?}"
    );

    // "Only the whole window came back": element covers >= 90% of the window.
    let plan = compute_semantic_zoom(
        click_at(4_000_000, 0.50, 0.50),
        "m_screen",
        &probe(
            Some(rect(0.0, 0.0, 0.95, 1.0)),
            None,
            Some(rect(0.0, 0.0, 1.0, 1.0)),
        ),
        &calm(),
        &[],
    );
    assert_eq!(cue(plan).3, ZoomLayer::ClickFallback);

    // Control larger than 55% of the screen.
    let plan = compute_semantic_zoom(
        click_at(4_000_000, 0.50, 0.50),
        "m_screen",
        &probe(Some(rect(0.1, 0.1, 0.8, 0.8)), None, None),
        &calm(),
        &[],
    );
    assert_eq!(cue(plan).3, ZoomLayer::ClickFallback);
}

#[test]
fn manual_cues_are_never_overwritten_and_auto_cues_may_be() {
    let click = click_at(4_000_000, 0.5, 0.5);
    let good = probe(Some(rect(0.4, 0.4, 0.2, 0.2)), None, None);

    // A manual cue overlapping [3.7s, 5.5s] on the same material locks the planner.
    let manual = vec![zoom_cue(
        "m1",
        [4_000_000, 6_000_000],
        1.8,
        ZoomOrigin::UserManual,
    )];
    assert_eq!(
        compute_semantic_zoom(click, "m_screen", &good, &calm(), &manual),
        ZoomPlan::LockedByManual
    );

    // Overlapping but automatic: may be recomputed.
    let auto = vec![zoom_cue(
        "a1",
        [4_000_000, 6_000_000],
        1.8,
        ZoomOrigin::SemanticAuto,
    )];
    assert!(matches!(
        compute_semantic_zoom(click, "m_screen", &good, &calm(), &auto),
        ZoomPlan::Cue { .. }
    ));

    // Manual cue elsewhere in time (or on another material) does not lock.
    let elsewhere = vec![zoom_cue(
        "m2",
        [10_000_000, 12_000_000],
        1.8,
        ZoomOrigin::UserManual,
    )];
    assert!(matches!(
        compute_semantic_zoom(click, "m_screen", &good, &calm(), &elsewhere),
        ZoomPlan::Cue { .. }
    ));
    // Boundaries: a manual cue ending exactly at our start does not overlap.
    let touching = vec![zoom_cue(
        "m3",
        [1_000_000, 3_700_000],
        1.8,
        ZoomOrigin::UserManual,
    )];
    assert!(matches!(
        compute_semantic_zoom(click, "m_screen", &good, &calm(), &touching),
        ZoomPlan::Cue { .. }
    ));
}

#[test]
fn lead_in_never_goes_below_source_zero() {
    let plan = compute_semantic_zoom(
        click_at(100_000, 0.5, 0.5),
        "m_screen",
        &probe(Some(rect(0.4, 0.4, 0.2, 0.2)), None, None),
        &calm(),
        &[],
    );
    assert_eq!(cue(plan).2, [0, 1_600_000]);
}
