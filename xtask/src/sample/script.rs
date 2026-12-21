//! The literal screenplay of the standard sample (plan M0-3).
//!
//! Everything here is hand-chosen so tests can pin it as fact:
//! - 30s, 1920x1080 @ 60fps, three pages switching at 8.0s and 20.0s;
//! - five click clusters (one of three clicks), covering named / unnamed / missing
//!   probe tiers, plus one click 200ms after a page switch to exercise L3 suppression;
//! - five mixed zh/en subtitle cues with word-level timing.

use lumen_ir::{ClickEvent, NormRect, ProbeResult, TimeUs};

pub const DURATION_US: i64 = 30_000_000;
pub const FPS: u32 = 60;
pub const CAMERA_FPS: u32 = 30;
pub const CANVAS: (u32, u32) = (1920, 1080);
pub const MIC_SAMPLE_RATE: u32 = 48_000;

/// One page of the recorded "app": background colour, title and the controls it shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub start_us: i64,
    pub end_us: i64,
    pub title: &'static str,
    pub bg: [u8; 3],
    /// `(label, optional probe name, rect)`; a `None` name is the "unnamed" tier.
    pub controls: Vec<(&'static str, Option<&'static str>, NormRect)>,
    /// Semantic container used when a small control is lifted one level.
    pub container: Option<(&'static str, NormRect)>,
    /// Words visible on this page: the local screen vocabulary.
    pub vocabulary: Vec<&'static str>,
}

/// A recorded click: when, where, which page control it hit (`None` = missing tier).
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptClick {
    pub id: &'static str,
    pub t_us: i64,
    pub u: f32,
    pub v: f32,
    pub hits_control: Option<usize>,
    /// Override: report no control even though the position lies on one.
    pub probe_missing: bool,
}

/// A subtitle sentence with its word timings (all Source Time, on the mic material).
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub words: Vec<(&'static str, i64, i64)>,
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> NormRect {
    NormRect { x, y, w, h }
}

pub fn pages() -> Vec<Page> {
    vec![
        Page {
            start_us: 0,
            end_us: 8_000_000,
            title: "Welcome",
            bg: [22, 38, 64],
            controls: vec![("Start", Some("Start"), rect(0.45, 0.55, 0.10, 0.08))],
            container: None,
            vocabulary: vec!["Welcome", "Start", "Lumen", "教程"],
        },
        Page {
            start_us: 8_000_000,
            end_us: 20_000_000,
            title: "Deploy",
            bg: [64, 28, 48],
            controls: vec![
                ("Deploy", Some("Deploy"), rect(0.68, 0.18, 0.10, 0.08)),
                ("", None, rect(0.10, 0.78, 0.20, 0.04)),
            ],
            container: Some(("Pipeline card", rect(0.60, 0.10, 0.30, 0.30))),
            vocabulary: vec!["Deploy", "Pipeline", "Settings", "部署", "构建"],
        },
        Page {
            start_us: 20_000_000,
            end_us: 30_000_000,
            title: "Logs",
            bg: [24, 56, 40],
            controls: vec![("Filter", Some("Filter"), rect(0.25, 0.26, 0.10, 0.08))],
            container: None,
            vocabulary: vec!["Logs", "Filter", "Build", "日志"],
        },
    ]
}

pub fn clicks() -> Vec<ScriptClick> {
    vec![
        ScriptClick {
            id: "clk_01",
            t_us: 2_500_000,
            u: 0.50,
            v: 0.59,
            hits_control: Some(0),
            probe_missing: false,
        },
        ScriptClick {
            id: "clk_02",
            t_us: 10_000_000,
            u: 0.73,
            v: 0.22,
            hits_control: Some(0),
            probe_missing: false,
        },
        ScriptClick {
            id: "clk_03",
            t_us: 10_400_000,
            u: 0.73,
            v: 0.22,
            hits_control: Some(0),
            probe_missing: false,
        },
        ScriptClick {
            id: "clk_04",
            t_us: 10_900_000,
            u: 0.74,
            v: 0.22,
            hits_control: Some(0),
            probe_missing: false,
        },
        ScriptClick {
            id: "clk_05",
            t_us: 14_000_000,
            u: 0.20,
            v: 0.80,
            hits_control: Some(1),
            probe_missing: false,
        },
        ScriptClick {
            id: "clk_06",
            t_us: 17_500_000,
            u: 0.85,
            v: 0.50,
            hits_control: None,
            probe_missing: true,
        },
        ScriptClick {
            id: "clk_07",
            t_us: 20_200_000,
            u: 0.30,
            v: 0.30,
            hits_control: Some(0),
            probe_missing: false,
        },
    ]
}

/// Mixed zh/en lines. "bu shu" is deliberately misheard as "部暑" so M2-2 calibration has
/// a real case to correct against the on-screen word "部署".
pub fn lines() -> Vec<Line> {
    vec![
        Line {
            words: vec![
                ("大家好", 800_000, 1_400_000),
                ("，", 1_400_000, 1_500_000),
                ("欢迎", 1_500_000, 2_000_000),
                ("来到", 2_000_000, 2_400_000),
                ("Lumen", 2_400_000, 3_000_000),
                ("教程", 3_000_000, 3_600_000),
            ],
        },
        Line {
            words: vec![
                ("点击", 9_200_000, 9_600_000),
                ("Deploy", 9_600_000, 10_300_000),
                ("按钮", 10_300_000, 10_800_000),
                ("部暑", 10_800_000, 11_300_000),
                ("应用", 11_300_000, 11_800_000),
                ("吧", 11_800_000, 12_400_000),
            ],
        },
        Line {
            words: vec![
                ("Then", 13_600_000, 13_900_000),
                ("check", 13_900_000, 14_300_000),
                ("the", 14_300_000, 14_500_000),
                ("build", 14_500_000, 14_900_000),
                ("logs", 14_900_000, 15_400_000),
                ("部署日志", 15_400_000, 16_000_000),
            ],
        },
        Line {
            words: vec![
                ("最后", 21_000_000, 21_400_000),
                ("查看", 21_400_000, 21_800_000),
                ("logs", 21_800_000, 22_300_000),
                ("，", 22_300_000, 22_400_000),
                ("确认", 22_400_000, 22_900_000),
                ("没有", 22_900_000, 23_300_000),
                ("报错", 23_300_000, 24_000_000),
            ],
        },
        Line {
            words: vec![
                ("That's", 25_000_000, 25_300_000),
                ("it", 25_300_000, 25_500_000),
                (",", 25_500_000, 25_600_000),
                ("thanks", 25_600_000, 26_000_000),
                ("for", 26_000_000, 26_200_000),
                ("watching", 26_200_000, 27_500_000),
            ],
        },
    ]
}

/// The page visible at `t_us`, if any.
pub fn page_at(t_us: i64) -> Option<Page> {
    pages()
        .into_iter()
        .find(|p| t_us >= p.start_us && t_us < p.end_us)
}

/// Page switches are the instants a new page starts (the first page is not a switch).
pub fn page_switches() -> Vec<i64> {
    pages().iter().skip(1).map(|p| p.start_us).collect()
}

/// True when a page switch happened within the 300ms before `t_us` (L3 guard input).
pub fn window_changed_within_300ms(t_us: i64) -> bool {
    page_switches()
        .iter()
        .any(|&s| t_us >= s && t_us < s + 300_000)
}

/// Clicks converted to the planner's input, with the probe outcome the sample's UIA
/// tier would have produced.
pub fn click_events() -> Vec<ClickEvent> {
    clicks()
        .into_iter()
        .map(|c| {
            let page = page_at(c.t_us).expect("every click happens inside the recording");
            let window = NormRect {
                x: 0.0,
                y: 0.0,
                w: 1.0,
                h: 1.0,
            };
            let (probe, name) = if c.probe_missing {
                (
                    ProbeResult {
                        element_rect: None,
                        container_rect: None,
                        window_rect: Some(window),
                    },
                    None,
                )
            } else {
                let (_, name, rect) = page.controls[c.hits_control.expect("click hits a control")];
                let container = page.container.map(|(_, r)| r);
                (
                    ProbeResult {
                        element_rect: Some(rect),
                        container_rect: container,
                        window_rect: Some(window),
                    },
                    name,
                )
            };
            ClickEvent {
                id: c.id.into(),
                sample: lumen_ir::ClickSample {
                    source_us: TimeUs(c.t_us),
                    u: c.u,
                    v: c.v,
                },
                probe,
                control_name: name.map(str::to_owned),
            }
        })
        .collect()
}
