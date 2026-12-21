//! The sample screenplay is pinned as fact (plan M0-3: 30s 1080p60, click clusters,
//! page switches, three probe tiers, mixed zh/en lines). Expected values below are the
//! screenplay's own literals, never recomputed from the generators under test.

use serde_json::Value;
use xtask::sample::script::{
    CANVAS, DURATION_US, FPS, MIC_SAMPLE_RATE, click_events, clicks, lines, page_at, pages,
    window_changed_within_300ms,
};
use xtask::sample::script::{Line, Page, ScriptClick};
use xtask::sample::script_io::{input_jsonl, semantic_jsonl, subtitle_segments, transcript_json};

fn jsonl(text: &str) -> Vec<Value> {
    text.lines()
        .map(|line| {
            serde_json::from_str(line).unwrap_or_else(|e| panic!("bad JSONL line {line:?}: {e}"))
        })
        .collect()
}

#[test]
fn screenplay_has_three_pages_switching_at_8s_and_20s() {
    let pages: Vec<Page> = pages();
    assert_eq!(pages.len(), 3);
    assert_eq!(
        pages.iter().map(|p| p.start_us).collect::<Vec<_>>(),
        [0, 8_000_000, 20_000_000]
    );
    assert_eq!(pages.last().unwrap().end_us, DURATION_US);
    assert_eq!((CANVAS, FPS, MIC_SAMPLE_RATE), ((1920, 1080), 60, 48_000));

    assert_eq!(page_at(7_999_999).unwrap().title, "Welcome");
    assert_eq!(page_at(8_000_000).unwrap().title, "Deploy");
    assert_eq!(page_at(19_999_999).unwrap().title, "Deploy");
    assert_eq!(page_at(20_000_000).unwrap().title, "Logs");
    assert_eq!(page_at(29_999_999).unwrap().title, "Logs");
    assert!(page_at(-1).is_none() && page_at(DURATION_US).is_none());
    assert_eq!(page_at(0).unwrap().bg, [22, 38, 64]);
}

#[test]
fn window_change_guard_sees_only_the_300ms_after_a_switch() {
    assert!(window_changed_within_300ms(8_000_000));
    assert!(window_changed_within_300ms(8_299_999));
    assert!(
        !window_changed_within_300ms(8_300_000),
        "300ms window is half-open"
    );
    assert!(window_changed_within_300ms(20_200_000));
    assert!(!window_changed_within_300ms(2_500_000));
}

#[test]
fn seven_clicks_form_five_clusters_and_five_steps() {
    let clicks: Vec<ScriptClick> = clicks();
    assert_eq!(clicks.len(), 7);
    let events = click_events();
    assert_eq!(events.len(), 7);
    assert_eq!(events[0].sample.source_us.0, 2_500_000);
    assert_eq!((events[1].sample.u, events[1].sample.v), (0.73, 0.22));

    let steps = lumen_ir::derive_steps("m_screen", &events);
    let titles: Vec<&str> = steps
        .iter()
        .map(|s| match &s.payload {
            lumen_ir::Payload::Step { title, .. } => title.as_str(),
            _ => unreachable!(),
        })
        .collect();
    assert_eq!(
        titles,
        [
            "Start",
            "Deploy",
            "点击 (0.20, 0.80)",
            "点击 (0.85, 0.50)",
            "Filter"
        ]
    );
    let ids: Vec<Vec<&str>> = steps
        .iter()
        .map(|s| match &s.payload {
            lumen_ir::Payload::Step { click_ids, .. } => {
                click_ids.iter().map(String::as_str).collect()
            }
            _ => unreachable!(),
        })
        .collect();
    assert_eq!(
        ids,
        [
            vec!["clk_01"],
            vec!["clk_02", "clk_03", "clk_04"],
            vec!["clk_05"],
            vec!["clk_06"],
            vec!["clk_07"]
        ]
    );
}

#[test]
fn probe_tiers_are_all_present_in_the_click_events() {
    let events = click_events();
    // Named: clk_01, 02..04, 07 · unnamed: clk_05 (rect, no name) · missing: clk_06 (no element).
    assert_eq!(events[0].control_name.as_deref(), Some("Start"));
    assert_eq!(events[1].control_name.as_deref(), Some("Deploy"));
    assert!(
        events[1].probe.container_rect.is_some(),
        "Deploy sits in a container"
    );
    assert_eq!(events[4].control_name, None);
    assert!(
        events[4].probe.element_rect.is_some(),
        "unnamed control still has a rect"
    );
    assert_eq!(
        events[5].probe.element_rect, None,
        "missing tier: nothing was found"
    );
    assert!(events.iter().all(|e| e.probe.window_rect.is_some()));
}

#[test]
fn zoom_plans_cover_layer1_layer2_and_layer3_suppression() {
    // One representative click per cluster (the first), planned with the product's own
    // planner against an empty zoom track.
    let events = click_events();
    let representatives = [&events[0], &events[1], &events[4], &events[5], &events[6]];
    let plans: Vec<lumen_ir::ZoomPlan> = representatives
        .iter()
        .map(|e| {
            lumen_ir::compute_semantic_zoom(
                e.sample,
                "m_screen",
                &e.probe,
                &lumen_ir::FrameState {
                    window_changed: window_changed_within_300ms(e.sample.source_us.0),
                    frame_diff_ratio: 0.0,
                },
                &[],
            )
        })
        .collect();
    let layer = |p: &lumen_ir::ZoomPlan| match p {
        lumen_ir::ZoomPlan::Cue { layer, .. } => Some(*layer),
        _ => None,
    };
    assert_eq!(layer(&plans[0]), Some(lumen_ir::ZoomLayer::SemanticControl));
    assert_eq!(layer(&plans[1]), Some(lumen_ir::ZoomLayer::SemanticControl));
    assert_eq!(layer(&plans[2]), Some(lumen_ir::ZoomLayer::SemanticControl));
    assert_eq!(layer(&plans[3]), Some(lumen_ir::ZoomLayer::ClickFallback));
    assert_eq!(
        plans[4],
        lumen_ir::ZoomPlan::Suppress,
        "click 200ms after the page switch"
    );
}

#[test]
fn input_jsonl_is_well_formed_with_clicks_window_events_and_60hz_moves() {
    let events = jsonl(&input_jsonl());
    assert!(events.len() > 1_500, "got {} events", events.len());
    let kind = |e: &Value| e["kind"].as_str().unwrap().to_owned();
    assert!(
        events
            .iter()
            .all(|e| e["t_us"].is_u64() || e["t_us"].is_i64())
    );
    assert!(
        events
            .iter()
            .all(|e| e["t_us"].as_i64().unwrap() >= 0 && e["t_us"].as_i64().unwrap() < DURATION_US)
    );

    let downs: Vec<i64> = events
        .iter()
        .filter(|e| kind(e) == "down")
        .map(|e| e["t_us"].as_i64().unwrap())
        .collect();
    let ups: Vec<i64> = events
        .iter()
        .filter(|e| kind(e) == "up")
        .map(|e| e["t_us"].as_i64().unwrap())
        .collect();
    assert_eq!(
        downs,
        [
            2_500_000, 10_000_000, 10_400_000, 10_900_000, 14_000_000, 17_500_000, 20_200_000
        ]
    );
    assert_eq!(ups.len(), downs.len());
    assert!(
        ups.iter().zip(&downs).all(|(u, d)| u > d),
        "every release follows its press"
    );

    let windows: Vec<i64> = events
        .iter()
        .filter(|e| kind(e) == "window")
        .map(|e| e["t_us"].as_i64().unwrap())
        .collect();
    assert_eq!(windows, [8_000_000, 20_000_000]);

    let moves_in_first_second = events
        .iter()
        .filter(|e| kind(e) == "move" && e["t_us"].as_i64().unwrap() < 1_000_000)
        .count();
    assert!(
        (58..=62).contains(&moves_in_first_second),
        "60Hz moves, got {moves_in_first_second}"
    );
    assert!(
        events
            .iter()
            .filter(|e| kind(e) == "move")
            .all(|e| e["u"].is_number() && e["v"].is_number())
    );
    // Events are time-ordered.
    let ts: Vec<i64> = events.iter().map(|e| e["t_us"].as_i64().unwrap()).collect();
    assert!(ts.windows(2).all(|w| w[0] <= w[1]));
}

#[test]
fn semantic_jsonl_has_one_line_per_click_with_its_tier_and_vocabulary() {
    let events = jsonl(&semantic_jsonl());
    assert_eq!(events.len(), 7);
    let tiers: Vec<&str> = events.iter().map(|e| e["tier"].as_str().unwrap()).collect();
    assert_eq!(
        tiers,
        [
            "named", "named", "named", "named", "unnamed", "missing", "named"
        ]
    );
    assert_eq!(events[0]["click_id"], "clk_01");
    assert_eq!(events[0]["element"]["name"], "Start");
    assert_eq!(events[1]["container"]["name"], "Pipeline card");
    assert!(events[4]["element"]["name"].is_null());
    assert!(events[5]["element"].is_null());
    assert!(
        events
            .iter()
            .all(|e| e["vocabulary"].as_array().is_some_and(|v| !v.is_empty()))
    );
    assert_eq!(events[0]["window"]["name"], "Welcome");
}

#[test]
fn lines_are_mixed_script_ordered_and_inside_the_duration() {
    let lines: Vec<Line> = lines();
    assert_eq!(lines.len(), 5);
    let text = |l: &Line| l.words.iter().map(|w| w.0).collect::<String>();
    assert!(
        lines.iter().any(|l| text(l)
            .chars()
            .any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))),
        "has CJK"
    );
    assert!(
        lines
            .iter()
            .any(|l| text(l).chars().any(|c| c.is_ascii_alphabetic())),
        "has Latin"
    );
    let spans: Vec<(i64, i64)> = lines
        .iter()
        .map(|l| (l.words.first().unwrap().1, l.words.last().unwrap().2))
        .collect();
    assert!(spans.iter().all(|(s, e)| s < e && *e <= DURATION_US));
    assert!(
        spans.windows(2).all(|w| w[0].1 < w[1].0),
        "lines do not overlap"
    );
    for l in &lines {
        assert!(
            l.words
                .windows(2)
                .all(|w| w[0].1 < w[0].2 && w[0].2 <= w[1].1),
            "word timings are monotonic"
        );
    }
    assert!(
        text(&lines[1]).contains("部暑"),
        "deliberate ASR mishearing for M2-2"
    );
}

#[test]
fn transcript_and_subtitle_segments_mirror_the_lines() {
    let raw: Value = serde_json::from_str(&transcript_json()).unwrap();
    let segs = raw["segments"].as_array().unwrap();
    assert_eq!(segs.len(), 5);
    assert_eq!(raw["engine"], "xtask-sample");
    assert!(segs.iter().all(|s| s["words"].as_array().is_some()));

    let cues = subtitle_segments();
    assert_eq!(cues.len(), 5);
    assert!(cues.iter().all(|c| matches!(c.anchor, lumen_ir::SegmentAnchor::Derived { ref anchor } if anchor.material_id == "m_mic")));
    let spans: Vec<[i64; 2]> = cues
        .iter()
        .map(|c| match c.anchor {
            lumen_ir::SegmentAnchor::Derived { ref anchor } => {
                [anchor.source[0].0, anchor.source[1].0]
            }
            _ => unreachable!(),
        })
        .collect();
    assert_eq!(spans[0], [800_000, 3_600_000]);
    assert_eq!(spans[4], [25_000_000, 27_500_000]);
    assert!(spans.windows(2).all(|w| w[0][1] < w[1][0]));
}
