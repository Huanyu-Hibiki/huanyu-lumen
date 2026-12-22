use std::path::Path;

use lumen_ir::{
    AnchorKind, Payload, ProjectIr, Segment, SegmentAnchor, SemanticVocabEntry, SourceAnchor,
    TimeUs, TrackKind, WordSpan, calibrate_subtitles, parse_semantic_vocabulary,
};

fn word(w: &str, s: i64, e: i64, confidence: f32) -> WordSpan {
    WordSpan {
        word: w.into(),
        source: [TimeUs(s), TimeUs(e)],
        confidence,
        corrected_from: None,
    }
}

fn cue(id: &str, s: i64, e: i64, words: Vec<WordSpan>) -> Segment {
    Segment {
        id: id.into(),
        anchor: SegmentAnchor::Derived {
            anchor: SourceAnchor {
                kind: AnchorKind::Source,
                material_id: "m_mic".into(),
                source: [TimeUs(s), TimeUs(e)],
            },
        },
        payload: Payload::Subtitle {
            text: words.iter().map(|w| w.word.as_str()).collect(),
            words,
        },
    }
}

fn sample_semantic_jsonl() -> &'static [u8] {
    r#"{"click_id":"clk_01","t_us":2500000,"element":{"name":"Start"},"container":null,"window":{"name":"Welcome"},"vocabulary":["Welcome","Start","Lumen","教程"]}
{"click_id":"clk_02","t_us":10000000,"element":{"name":"Deploy"},"container":{"name":"Pipeline card"},"window":{"name":"Deploy"},"vocabulary":["Deploy","Pipeline","Settings","部署","构建"]}
{"click_id":"clk_07","t_us":20200000,"element":{"name":"Filter"},"container":null,"window":{"name":"Logs"},"vocabulary":["Logs","Filter","Build","日志"]}
"#
    .as_bytes()
}

#[test]
fn calibrates_real_sample_package_bushu_without_false_positives() {
    let sample_dir =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.scratch/samples/lumen-sample.lumenproj");
    let (subs, semantic_bytes) = if sample_dir.exists() {
        let ir: ProjectIr =
            serde_json::from_slice(&std::fs::read(sample_dir.join("project.json")).unwrap())
                .unwrap();
        let subs = ir.track(TrackKind::Subtitle).unwrap().segments.clone();
        let sem = std::fs::read(sample_dir.join("telemetry/semantic.jsonl")).unwrap();
        (subs, sem)
    } else {
        let subs = vec![
            cue(
                "u1",
                800_000,
                3_600_000,
                vec![
                    word("大家好", 800_000, 1_400_000, 0.95),
                    word("，", 1_400_000, 1_500_000, 0.95),
                    word("欢迎", 1_500_000, 2_000_000, 0.95),
                    word("来到", 2_000_000, 2_400_000, 0.95),
                    word("Lumen", 2_400_000, 3_000_000, 0.95),
                    word("教程", 3_000_000, 3_600_000, 0.95),
                ],
            ),
            cue(
                "u2",
                9_200_000,
                12_400_000,
                vec![
                    word("点击", 9_200_000, 9_600_000, 0.95),
                    word("Deploy", 9_600_000, 10_300_000, 0.95),
                    word("按钮", 10_300_000, 10_800_000, 0.95),
                    word("部暑", 10_800_000, 11_300_000, 0.62),
                    word("应用", 11_300_000, 11_800_000, 0.95),
                    word("吧", 11_800_000, 12_400_000, 0.95),
                ],
            ),
        ];
        (subs, sample_semantic_jsonl().to_vec())
    };

    let entries = parse_semantic_vocabulary(&semantic_bytes);
    assert!(!entries.is_empty(), "semantic vocabulary must parse");
    let report = calibrate_subtitles(&subs, &entries);
    assert_eq!(
        report.changes.len(),
        1,
        "expected exactly one fix: {:?}",
        report.changes
    );
    assert_eq!(report.changes[0].original, "部暑");
    assert_eq!(report.changes[0].replacement, "部署");

    let u2 = report.segments.iter().find(|s| s.id == "u2").unwrap();
    let Payload::Subtitle { text, words } = &u2.payload else {
        panic!("expected subtitle");
    };
    assert_eq!(text, "点击Deploy按钮部署应用吧");
    let fixed = words.iter().find(|w| w.word == "部署").expect("部署 word");
    assert_eq!(fixed.corrected_from.as_deref(), Some("部暑"));

    // Guardrail: ordinary words stay untouched.
    let protected = [
        "大家好",
        "欢迎",
        "来到",
        "Lumen",
        "教程",
        "Deploy",
        "build",
        "logs",
        "报错",
        "thanks",
    ];
    for seg in &report.segments {
        if let Payload::Subtitle { words, .. } = &seg.payload {
            for w in words {
                if protected.contains(&w.word.as_str()) {
                    assert!(
                        w.corrected_from.is_none(),
                        "protected word `{}` was falsely altered: {w:?}",
                        w.word
                    );
                }
            }
        }
    }
}

#[test]
fn terminology_benchmark_hit_rate_and_false_replacement_gate() {
    let entries = vec![
        SemanticVocabEntry {
            t_us: TimeUs(10_000_000),
            terms: vec![
                "部署",
                "构建",
                "日志",
                "框架",
                "缓存",
                "插件",
                "编译",
                "端口",
                "Lumen",
                "Deploy",
                "Pipeline",
                "TypeScript",
                "Build",
                "Logs",
                "Filter",
                "Start",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
        },
        SemanticVocabEntry {
            t_us: TimeUs(25_000_000),
            terms: vec!["容器".into()], // outside ±3s window for cues at 10 s
        },
    ];

    let positive_cases: Vec<(&str, Vec<WordSpan>, &str)> = vec![
        (
            "p1",
            vec![word("部暑", 10_000_000, 10_400_000, 0.62)],
            "部署",
        ),
        (
            "p2",
            vec![word("构健", 10_000_000, 10_400_000, 0.70)],
            "构建",
        ),
        (
            "p3",
            vec![word("日治", 10_000_000, 10_400_000, 0.68)],
            "日志",
        ),
        (
            "p4",
            vec![word("宽架", 10_000_000, 10_400_000, 0.65)],
            "框架",
        ),
        (
            "p5",
            vec![word("缓寸", 10_000_000, 10_400_000, 0.64)],
            "缓存",
        ),
        (
            "p6",
            vec![word("插建", 10_000_000, 10_400_000, 0.72)],
            "插件",
        ),
        (
            "p7",
            vec![word("边译", 10_000_000, 10_400_000, 0.70)],
            "编译",
        ),
        (
            "p8",
            vec![word("端扣", 10_000_000, 10_400_000, 0.66)],
            "端口",
        ),
        (
            "p9",
            vec![
                word("部", 10_000_000, 10_200_000, 0.70),
                word("暑", 10_200_000, 10_400_000, 0.70),
            ],
            "部署",
        ),
        (
            "p10",
            vec![word("Luman", 10_000_000, 10_400_000, 0.70)],
            "Lumen",
        ),
        (
            "p11",
            vec![word("Deploi", 10_000_000, 10_400_000, 0.70)],
            "Deploy",
        ),
        (
            "p12",
            vec![word("Pipelin", 10_000_000, 10_400_000, 0.70)],
            "Pipeline",
        ),
        (
            "p13",
            vec![word("TypeScrip", 10_000_000, 10_400_000, 0.70)],
            "TypeScript",
        ),
        (
            "p14",
            vec![word("typescript", 10_000_000, 10_400_000, 0.90)],
            "TypeScript",
        ),
    ];
    let negative_cases: Vec<(&str, &str, f32)> = vec![
        ("n1", "容气", 0.60),   // term "容器" is at 25 s (outside ±3 s window)
        ("n2", "部", 0.95),     // single CJK char
        ("n3", "build", 0.95),  // ordinary lowercase English word, high confidence
        ("n4", "logs", 0.95),   // ordinary lowercase English word, high confidence
        ("n5", "filter", 0.95), // ordinary lowercase English word, high confidence
        ("n6", "start", 0.95),  // ordinary lowercase English word, high confidence
        ("n7", "按钮", 0.95),   // unrelated word
        ("n8", "应用", 0.95),   // unrelated word
    ];

    let mut segs: Vec<Segment> = positive_cases
        .iter()
        .map(|(id, words, _)| cue(id, 10_000_000, 10_500_000, words.clone()))
        .collect();
    for (id, w, conf) in &negative_cases {
        segs.push(cue(
            id,
            10_000_000,
            10_500_000,
            vec![word(w, 10_000_000, 10_400_000, *conf)],
        ));
    }

    let report = calibrate_subtitles(&segs, &entries);
    let mut hits = 0usize;
    for (id, _, expected) in &positive_cases {
        let seg = report.segments.iter().find(|s| s.id == *id).unwrap();
        if let Payload::Subtitle { words, .. } = &seg.payload
            && words
                .iter()
                .any(|w| w.word == *expected && w.corrected_from.is_some())
        {
            hits += 1;
        }
    }
    let hit_rate = hits as f64 / positive_cases.len() as f64;
    assert!(
        hit_rate >= 0.90,
        "hit rate too low: {hits}/{} ({:.1}%)",
        positive_cases.len(),
        hit_rate * 100.0
    );

    let mut false_hits = Vec::new();
    for (id, orig, _) in &negative_cases {
        let seg = report.segments.iter().find(|s| s.id == *id).unwrap();
        if let Payload::Subtitle { words, .. } = &seg.payload
            && (words[0].word != *orig || words[0].corrected_from.is_some())
        {
            false_hits.push((*id, orig, words[0].word.clone()));
        }
    }
    assert!(
        false_hits.is_empty(),
        "false replacements detected: {false_hits:?}"
    );
}
