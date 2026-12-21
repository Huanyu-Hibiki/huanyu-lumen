//! Serializes the screenplay into the package's read-only inputs: `input.jsonl`,
//! `semantic.jsonl`, `transcript/raw.json`, and the subtitle track segments.

use lumen_ir::{NormRect, Segment, TimeUs};

use super::script::{DURATION_US, click_events, clicks, lines, page_at, pages};

/// Mouse motion model: the pointer rests where it last clicked and glides linearly to
/// the next click target during the 1.5s before it. Sampled at 60Hz.
const MOVE_PERIOD_US: i64 = 1_000_000 / 60;
const GLIDE_LEAD_US: i64 = 1_500_000;
const PRESS_DURATION_US: i64 = 120_000;
const REST_POSITION: (f32, f32) = (0.05, 0.05);

/// `telemetry/input.jsonl`: 60Hz mouse moves between clicks, button down/up pairs at
/// clicks, and `window` events at page switches.
pub fn input_jsonl() -> String {
    use serde_json::json;
    let clicks = clicks();
    let mut events: Vec<(i64, serde_json::Value)> = Vec::new();

    for c in &clicks {
        events.push((
            c.t_us,
            json!({ "t_us": c.t_us, "kind": "down", "button": "left", "u": c.u, "v": c.v }),
        ));
        events.push((c.t_us + PRESS_DURATION_US, json!({ "t_us": c.t_us + PRESS_DURATION_US, "kind": "up", "button": "left", "u": c.u, "v": c.v })));
    }
    for (i, page) in pages().iter().enumerate().skip(1) {
        events.push((page.start_us, json!({ "t_us": page.start_us, "kind": "window", "name": page.title, "page": i as u32 })));
    }

    let mut tick = 0_i64;
    while tick < DURATION_US {
        // Where the pointer rests: at the last click so far, or at the start position.
        let rest = clicks
            .iter()
            .rfind(|c| c.t_us <= tick)
            .map(|c| (c.u, c.v))
            .unwrap_or(REST_POSITION);
        let (u, v) = match clicks.iter().find(|c| c.t_us > tick) {
            Some(c) if c.t_us - tick <= GLIDE_LEAD_US => {
                let k = (c.t_us - tick) as f32 / GLIDE_LEAD_US as f32;
                (c.u + (rest.0 - c.u) * k, c.v + (rest.1 - c.v) * k)
            }
            _ => rest,
        };
        events.push((
            tick,
            json!({ "t_us": tick, "kind": "move", "u": round3(u), "v": round3(v) }),
        ));
        tick += MOVE_PERIOD_US;
    }
    events.sort_by_key(|(t, _)| *t);
    events
        .iter()
        .map(|(_, e)| e.to_string())
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

fn round3(x: f32) -> f32 {
    (x * 1000.0).round() / 1000.0
}

fn rect_json(r: NormRect) -> serde_json::Value {
    serde_json::json!([round3(r.x), round3(r.y), round3(r.w), round3(r.h)])
}

/// `telemetry/semantic.jsonl`: one line per click with its probe result and vocabulary.
pub fn semantic_jsonl() -> String {
    use serde_json::json;
    click_events()
        .iter()
        .map(|e| {
            let page = page_at(e.sample.source_us.0).expect("click inside the recording");
            let tier = match (e.probe.element_rect, e.control_name.as_deref()) {
                (None, _) => "missing",
                (Some(_), None) => "unnamed",
                (Some(_), Some(_)) => "named",
            };
            json!({
                "t_us": e.sample.source_us.0,
                "trigger": "click",
                "click_id": e.id,
                "u": e.sample.u,
                "v": e.sample.v,
                "tier": tier,
                "element": e.probe.element_rect.map(|r| json!({ "name": e.control_name, "rect": rect_json(r) })),
                "container": e.probe.container_rect.map(|r| json!({ "name": page.container.map(|(n, _)| n), "rect": rect_json(r) })),
                "window": { "name": page.title, "rect": [0.0, 0.0, 1.0, 1.0] },
                "vocabulary": page.vocabulary,
            })
            .to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

/// Join words the way a subtitle line is displayed: spaces between Latin words only.
pub fn display_text(words: &[(&str, i64, i64)]) -> String {
    let mut out = String::new();
    for (i, (w, _, _)) in words.iter().enumerate() {
        if i > 0 {
            let prev = words[i - 1].0;
            let latin = |s: &str| s.chars().next().is_some_and(|c| c.is_ascii_alphabetic());
            let punct = |s: &str| s.chars().next().is_some_and(|c| !c.is_alphanumeric());
            if latin(prev) && latin(w) && !punct(w) {
                out.push(' ');
            }
        }
        out.push_str(w);
    }
    out
}

fn confidence(word: &str) -> f32 {
    // The deliberate mishearing gets a realistic low confidence.
    if word == "部暑" { 0.62 } else { 0.95 }
}

/// `transcript/raw.json`: word-level ASR output mirroring [`lines`].
pub fn transcript_json() -> String {
    use serde_json::json;
    let segments: Vec<serde_json::Value> = lines()
        .iter()
        .map(|l| {
            json!({
                "text": display_text(&l.words),
                "source": [l.words.first().unwrap().1, l.words.last().unwrap().2],
                "words": l.words.iter().map(|(w, s, e)| json!({ "word": w, "source": [s, e], "confidence": confidence(w) })).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({ "engine": "xtask-sample", "model": "none", "language": "zh+en", "segments": segments })
        .to_string()
}

/// Subtitle track segments (one per line) anchored on the mic material.
pub fn subtitle_segments() -> Vec<Segment> {
    lines()
        .iter()
        .enumerate()
        .map(|(i, l)| Segment {
            id: format!("u{}", i + 1),
            anchor: lumen_ir::SegmentAnchor::Derived {
                anchor: lumen_ir::SourceAnchor {
                    kind: lumen_ir::AnchorKind::Source,
                    material_id: "m_mic".into(),
                    source: [
                        TimeUs(l.words.first().unwrap().1),
                        TimeUs(l.words.last().unwrap().2),
                    ],
                },
            },
            payload: lumen_ir::Payload::Subtitle {
                text: display_text(&l.words),
                words: l
                    .words
                    .iter()
                    .map(|(w, s, e)| lumen_ir::WordSpan {
                        word: (*w).into(),
                        source: [TimeUs(*s), TimeUs(*e)],
                        confidence: confidence(w),
                        corrected_from: None,
                    })
                    .collect(),
            },
        })
        .collect()
}
