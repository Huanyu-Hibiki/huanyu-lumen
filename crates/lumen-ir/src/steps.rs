//! Click clustering and `step` derivation (architecture §7.1, decision I2).
//!
//! Clicks closer than [`CLUSTER_GAP_US`] in time and [`CLUSTER_RADIUS`] on screen merge
//! into one cluster; each cluster becomes one editable `step` segment. Inputs are the
//! recorded telemetry plus probe results, so the derivation is fully offline-testable.

use crate::framing::{ClickSample, DWELL_US, ProbeResult};
use crate::model::{AnchorKind, Segment, SegmentAnchor, SourceAnchor};
use crate::payload::Payload;
use crate::time::TimeUs;

/// Consecutive clicks less than this apart may merge (decision T8: "< 0.9s 同区域").
pub const CLUSTER_GAP_US: i64 = 900_000;
/// Two clicks within this normalized screen distance are "the same region".
/// Assumption pending E1/E2 probe data; tune here when the numbers arrive.
pub const CLUSTER_RADIUS: f32 = 0.05;
/// Inclusive-boundary tolerance so `0.5 + 0.05 - 0.5` still counts as "at the radius".
const CLUSTER_RADIUS_EPSILON: f32 = 1e-6;

/// One recorded click with its lightweight probe outcome.
#[derive(Debug, Clone, PartialEq)]
pub struct ClickEvent {
    /// Stable ID from `telemetry/input.jsonl` (e.g. `clk_17`).
    pub id: String,
    pub sample: ClickSample,
    pub probe: ProbeResult,
    /// Control name from the probe, when it had one.
    pub control_name: Option<String>,
}

impl ClickEvent {
    pub fn new(id: &str, source_us: i64, u: f32, v: f32, control_name: Option<&str>) -> Self {
        ClickEvent {
            id: id.into(),
            sample: ClickSample {
                source_us: TimeUs(source_us),
                u,
                v,
            },
            probe: ProbeResult::default(),
            control_name: control_name.map(str::to_owned),
        }
    }

    pub fn with_probe(mut self, probe: ProbeResult) -> Self {
        self.probe = probe;
        self
    }
}

/// Groups clicks into clusters, returning indices into `clicks` in time order.
/// A new cluster starts whenever the gap to the previous click is `>= CLUSTER_GAP_US`
/// or the screen distance exceeds `CLUSTER_RADIUS`.
pub fn cluster_clicks(clicks: &[ClickEvent]) -> Vec<Vec<usize>> {
    // Stable sort by time keeps the input order for simultaneous clicks.
    let mut order: Vec<usize> = (0..clicks.len()).collect();
    order.sort_by_key(|&i| clicks[i].sample.source_us.0);

    let mut clusters: Vec<Vec<usize>> = Vec::new();
    for i in order {
        let cur = clicks[i].sample;
        let joins_previous = match clusters.last().and_then(|c| c.last()) {
            None => false,
            Some(&prev_idx) => {
                let prev = clicks[prev_idx].sample;
                let gap = cur.source_us.0 - prev.source_us.0;
                let (du, dv) = (cur.u - prev.u, cur.v - prev.v);
                gap < CLUSTER_GAP_US
                    && (du * du + dv * dv).sqrt() <= CLUSTER_RADIUS + CLUSTER_RADIUS_EPSILON
            }
        };
        match clusters.last_mut() {
            Some(cluster) if joins_previous => cluster.push(i),
            _ => clusters.push(vec![i]),
        }
    }
    clusters
}

/// Derives one `step` segment per click cluster, anchored on `material_id`.
///
/// Title: the control name of the first named click in the cluster, else a coordinate
/// placeholder. Span: first click to `DWELL_US` after the last click. IDs are `p1..pN`.
pub fn derive_steps(material_id: &str, clicks: &[ClickEvent]) -> Vec<Segment> {
    cluster_clicks(clicks)
        .into_iter()
        .enumerate()
        .map(|(n, cluster)| {
            let first = clicks[cluster[0]].sample;
            let last = clicks[*cluster.last().expect("clusters are never empty")].sample;
            let title = cluster
                .iter()
                .filter_map(|&i| clicks[i].control_name.as_deref())
                .next()
                .map(str::to_owned)
                .unwrap_or_else(|| placeholder_title(&first));
            let click_ids = cluster.iter().map(|&i| clicks[i].id.clone()).collect();
            Segment {
                id: format!("p{}", n + 1),
                anchor: SegmentAnchor::Derived {
                    anchor: SourceAnchor {
                        kind: AnchorKind::Source,
                        material_id: material_id.to_owned(),
                        source: [first.source_us, TimeUs(last.source_us.0 + DWELL_US)],
                    },
                },
                payload: Payload::Step { title, click_ids },
            }
        })
        .collect()
}

/// Coordinate placeholder used when no click in a cluster hit a named control.
pub fn placeholder_title(sample: &ClickSample) -> String {
    format!("点击 ({:.2}, {:.2})", sample.u, sample.v)
}
