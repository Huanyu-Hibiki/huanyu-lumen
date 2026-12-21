//! Click clustering and step derivation (architecture §7.1, decision I2). Click timeline
//! below is hand-constructed; expected clusters, titles and spans are literals.

use lumen_ir::{
    CLUSTER_GAP_US, CLUSTER_RADIUS, ClickEvent, NormRect, Payload, ProbeResult, TimeUs,
    cluster_clicks, derive_steps, placeholder_title,
};

fn click(id: &str, us: i64, u: f32, v: f32, name: Option<&str>) -> ClickEvent {
    ClickEvent::new(id, us, u, v, name)
}

/// c0 (0.5, 0.5) t=0 · c1 (0.52, 0.5) t=0.5s · c2 (0.52, 0.5) t=1.2s · c3 (0.52, 0.5) t=3.0s · c4 (0.9, 0.9) t=3.5s
fn timeline() -> Vec<ClickEvent> {
    vec![
        click("c0", 0, 0.50, 0.50, Some("部署")),
        click("c1", 500_000, 0.52, 0.50, None),
        click("c2", 1_200_000, 0.52, 0.50, None),
        click("c3", 3_000_000, 0.52, 0.50, None),
        click("c4", 3_500_000, 0.90, 0.90, None),
    ]
}

fn step(segment: &lumen_ir::Segment) -> (String, Vec<String>, [i64; 2], &str, String) {
    let lumen_ir::SegmentAnchor::Derived { anchor } = &segment.anchor else {
        panic!("step must be source-anchored")
    };
    match &segment.payload {
        Payload::Step { title, click_ids } => (
            title.clone(),
            click_ids.clone(),
            [anchor.source[0].0, anchor.source[1].0],
            &segment.id,
            anchor.material_id.clone(),
        ),
        other => panic!("not a step: {other:?}"),
    }
}

#[test]
fn clicks_merge_when_close_in_time_and_on_screen() {
    // c1 joins c0: gap 0.5s < 0.9s, distance 0.02 <= 0.05. c2 joins: gap 0.7s, same spot.
    // c3 starts a new cluster: gap 1.8s. c4 starts another: gap 0.5s but distance ~0.54.
    assert_eq!(
        cluster_clicks(&timeline()),
        vec![vec![0, 1, 2], vec![3], vec![4]]
    );
}

#[test]
fn cluster_boundaries_are_strict_in_time_and_inclusive_in_space() {
    // Gap exactly 0.9s is NOT "< 0.9s": new cluster.
    let exact_gap = vec![
        click("a", 0, 0.5, 0.5, None),
        click("b", CLUSTER_GAP_US, 0.5, 0.5, None),
    ];
    assert_eq!(cluster_clicks(&exact_gap), vec![vec![0], vec![1]]);
    // One microsecond less merges.
    let just_under = vec![
        click("a", 0, 0.5, 0.5, None),
        click("b", CLUSTER_GAP_US - 1, 0.5, 0.5, None),
    ];
    assert_eq!(cluster_clicks(&just_under), vec![vec![0, 1]]);
    // Distance exactly CLUSTER_RADIUS is still "the same region".
    let exact_radius = vec![
        click("a", 0, 0.5, 0.5, None),
        click("b", 100_000, 0.5 + CLUSTER_RADIUS, 0.5, None),
    ];
    assert_eq!(cluster_clicks(&exact_radius), vec![vec![0, 1]]);
}

#[test]
fn clustering_orders_by_time_even_when_input_is_unsorted() {
    let mut shuffled = timeline();
    shuffled.swap(0, 4);
    shuffled.swap(1, 3);
    let clusters = cluster_clicks(&shuffled);
    let ids: Vec<Vec<&str>> = clusters
        .iter()
        .map(|c| c.iter().map(|&i| shuffled[i].id.as_str()).collect())
        .collect();
    assert_eq!(ids, vec![vec!["c0", "c1", "c2"], vec!["c3"], vec!["c4"]]);
}

#[test]
fn each_cluster_becomes_one_step_titled_by_its_first_named_control() {
    let steps = derive_steps("m_screen", &timeline());
    assert_eq!(steps.len(), 3);

    // Cluster [c0, c1, c2]: named "部署" at c0; span 0 .. 1.2s + 1.5s dwell.
    let (title, click_ids, span, id, material) = step(&steps[0]);
    assert_eq!(id, "p1");
    assert_eq!(title, "部署");
    assert_eq!(click_ids, vec!["c0", "c1", "c2"]);
    assert_eq!(span, [0, 2_700_000]);
    assert_eq!(material, "m_screen");

    // Cluster [c3]: unnamed => coordinate placeholder of the first click.
    let (title, click_ids, span, id, _) = step(&steps[1]);
    assert_eq!(id, "p2");
    assert_eq!(title, placeholder_title(&timeline()[3].sample));
    assert_eq!(click_ids, vec!["c3"]);
    assert_eq!(span, [3_000_000, 4_500_000]);

    let (title, _, _, id, _) = step(&steps[2]);
    assert_eq!(id, "p3");
    assert_eq!(title, placeholder_title(&timeline()[4].sample));
}

#[test]
fn a_named_later_click_supplies_the_title_when_the_first_is_unnamed() {
    let clicks = vec![
        click("x", 0, 0.5, 0.5, None),
        click("y", 200_000, 0.51, 0.5, Some("运行")),
    ];
    let steps = derive_steps("m_screen", &clicks);
    assert_eq!(step(&steps[0]).0, "运行");
}

#[test]
fn empty_input_yields_nothing() {
    assert!(cluster_clicks(&[]).is_empty());
    assert!(derive_steps("m_screen", &[]).is_empty());
}

#[test]
fn placeholder_is_a_click_with_two_decimal_coordinates() {
    let e = ClickEvent::new("k", 0, 0.734f32, 0.2f32, None).with_probe(ProbeResult {
        element_rect: Some(NormRect {
            x: 0.0,
            y: 0.0,
            w: 0.1,
            h: 0.1,
        }),
        ..ProbeResult::default()
    });
    assert_eq!(placeholder_title(&e.sample), "点击 (0.73, 0.20)");
    assert_eq!(e.sample.source_us, TimeUs(0));
}
