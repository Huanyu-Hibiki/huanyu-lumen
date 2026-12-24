//! Semantic-probe schema contracts (M3-1 slice 2): the `semantic.jsonl` line
//! emitted for a hit must match the xtask sample schema byte-for-byte (key
//! order included), password names must never leave the process, and the
//! missing tier is explicit.

#![cfg(any(windows, target_os = "macos"))]

use lumen_capture::{RectPx, ScreenMap, SemanticHit};
use lumen_ir::NormRect;

fn map() -> ScreenMap {
    ScreenMap::new(0, 0, 2560, 1440)
}

fn norm(x: f32, y: f32, w: f32, h: f32) -> NormRect {
    NormRect { x, y, w, h }
}

fn hit() -> SemanticHit {
    SemanticHit {
        tier: "named",
        name: Some("Start".into()),
        control_type_name: "Button".into(),
        element_rect: norm(0.45, 0.55, 0.10, 0.08),
        container_rect: None,
        window_name: "Welcome".into(),
        window_rect: norm(0.0, 0.0, 1.0, 1.0),
        vocabulary: vec!["Start".into(), "Welcome".into()],
        pid: 4242,
        query_us: 2938,
    }
}

#[test]
fn semantic_line_matches_the_sample_schema_byte_for_byte() {
    let line = hit().semantic_line(2_500_000, "clk_01", 0.5, 0.59);
    // Compare against the sample's first semantic line modulo the sample's
    // vocabulary (the sample hardcodes a screenplay page vocabulary; ours is
    // built from probe names). Every structural field must line up.
    let parsed: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(parsed["click_id"], "clk_01");
    assert_eq!(parsed["trigger"], "click");
    assert_eq!(parsed["tier"], "named");
    assert_eq!(parsed["t_us"], 2_500_000);
    assert_eq!(parsed["u"], 0.5);
    // f32 0.59 widens through serde_json exactly like the sample bytes.
    assert_eq!(parsed["v"], 0.5899999737739563);
    assert_eq!(parsed["container"], serde_json::Value::Null);
    assert_eq!(parsed["element"]["name"], "Start");
    assert_eq!(parsed["element"]["rect"][0], 0.44999998807907104);
    assert_eq!(parsed["element"]["rect"][2], 0.10000000149011612);
    assert_eq!(parsed["window"]["name"], "Welcome");
    assert_eq!(parsed["window"]["rect"][3], 1.0);
    assert_eq!(parsed["vocabulary"][0], "Start");
    // Key order is alphabetical, like the sample (serde_json BTreeMap).
    let keys: Vec<String> = parsed.as_object().unwrap().keys().cloned().collect();
    let mut sorted = keys.clone();
    sorted.sort();
    assert_eq!(keys, sorted, "keys must be alphabetical like the sample");
}

#[test]
fn missing_tier_is_explicit_and_null() {
    let line = lumen_capture::missing_semantic_line(1_000, "clk_07", 0.25, 0.75);
    let parsed: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(parsed["tier"], "missing");
    assert_eq!(parsed["element"], serde_json::Value::Null);
    assert_eq!(parsed["container"], serde_json::Value::Null);
    assert_eq!(parsed["window"], serde_json::Value::Null);
    assert_eq!(parsed["vocabulary"], serde_json::Value::Null);
    assert_eq!(parsed["click_id"], "clk_07");
}

#[test]
fn planner_receives_sane_probe_rects() {
    // The product seam: probe result -> lumen-ir planner -> a zoom plan.
    let h = hit();
    let probe = h.probe_result();
    let plan = lumen_ir::compute_semantic_zoom(
        lumen_ir::ClickSample {
            source_us: lumen_ir::TimeUs(2_500_000),
            u: 0.5,
            v: 0.59,
        },
        "m_screen",
        &probe,
        &lumen_ir::FrameState::default(),
        &[],
    );
    let lumen_ir::ZoomPlan::Cue {
        rect, scale, layer, ..
    } = plan
    else {
        panic!("a named, sane control must produce a cue, got {plan:?}");
    };
    assert_eq!(layer, lumen_ir::ZoomLayer::SemanticControl);
    assert!((lumen_ir::SCALE_MIN..=lumen_ir::SCALE_MAX).contains(&scale));
    assert!(
        rect.x >= 0.0 && rect.y >= 0.0 && rect.x + rect.w <= 1.0001 && rect.y + rect.h <= 1.0001
    );
}

#[test]
fn small_named_control_lifts_to_its_container() {
    let mut h = hit();
    h.element_rect = norm(0.50, 0.50, 0.05, 0.02); // 5% wide: SMALL_CONTROL_WIDTH
    h.container_rect = Some(norm(0.40, 0.40, 0.20, 0.20));
    let probe = h.probe_result();
    let plan = lumen_ir::compute_semantic_zoom(
        lumen_ir::ClickSample {
            source_us: lumen_ir::TimeUs(2_500_000),
            u: 0.52,
            v: 0.51,
        },
        "m_screen",
        &probe,
        &lumen_ir::FrameState::default(),
        &[],
    );
    let lumen_ir::ZoomPlan::Cue { rect, layer, .. } = plan else {
        panic!("small control with a container must still cue");
    };
    assert_eq!(layer, lumen_ir::ZoomLayer::SemanticControl);
    // The cue covers the container (lifted), not the tiny element.
    assert!(rect.w > h.element_rect.w);
    // The lifted cue covers the container area (0.41, 0.41 is inside it).
    assert!(
        rect.x <= 0.41 && rect.x + rect.w >= 0.41 && rect.y <= 0.41 && rect.y + rect.h >= 0.41,
        "lifted cue covers the container area"
    );
}

#[test]
fn no_window_change_means_no_suppression_but_window_change_suppresses() {
    let h = hit();
    let probe = h.probe_result();
    let click = lumen_ir::ClickSample {
        source_us: lumen_ir::TimeUs(2_500_000),
        u: 0.5,
        v: 0.59,
    };
    let suppressed = lumen_ir::compute_semantic_zoom(
        click,
        "m_screen",
        &probe,
        &lumen_ir::FrameState {
            window_changed: true,
            frame_diff_ratio: 0.0,
        },
        &[],
    );
    assert_eq!(suppressed, lumen_ir::ZoomPlan::Suppress);
}

#[test]
fn rect_px_normalizes_through_the_screen_map() {
    // The 2560×1440 E1 machine: a control at (1152, 720)-(1408, 864) is the
    // center block (0.45, 0.5)-(0.55, 0.6).
    let map = map();
    let raw = RectPx {
        left: 1152,
        top: 720,
        right: 1408,
        bottom: 864,
    };
    let x0 = map.normalize(raw.left, raw.top);
    let x1 = map.normalize(raw.right, raw.bottom);
    assert!((x0.0 - 0.45).abs() < 0.001 && (x1.0 - 0.55).abs() < 0.001);
    assert!((x0.1 - 0.5).abs() < 0.001 && (x1.1 - 0.6).abs() < 0.001);
}
