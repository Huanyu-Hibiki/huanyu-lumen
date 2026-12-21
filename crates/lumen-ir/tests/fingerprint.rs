//! Fingerprint contract. Expected digests are **independent vectors**: they were
//! produced by Python `hashlib` over the framing specified in `src/fingerprint.rs`,
//! then hard-coded here. Changing the canonical form in Rust must change these values.

use lumen_ir::{ContextInputs, ProjectIr, context_fingerprint};

fn golden() -> ProjectIr {
    let json = include_str!("fixtures/project-v2.json");
    serde_json::from_str(json).expect("architecture §5.2 literal project.json must deserialize")
}

#[test]
fn golden_project_fingerprint_matches_independent_vector() {
    assert_eq!(
        golden().project_fingerprint().as_str(),
        "sha256:5d03c1d07ccc9483a2796615ea20ccbb5300ecf19025dd16d7279ab9ecd7b486"
    );
}

#[test]
fn context_fingerprint_matches_independent_vectors() {
    /// `(input_jsonl, semantic_jsonl, transcript_json, expected)`
    type Vector<'a> = (&'a [u8], &'a [u8], Option<&'a [u8]>, &'a str);
    let cases: [Vector<'_>; 3] = [
        (
            b"{\"t\":1}\n",
            b"",
            None,
            "sha256:dd860e588835af19658d004d3d9966ef3a1cc9bc4c4195fc204f798bc10acb91",
        ),
        (
            b"{\"t\":1}\n",
            b"{\"kind\":\"named\"}\n",
            Some(b"{\"words\":[]}"),
            "sha256:3b635fe35968563b5c1472b37f816b7367caf55e58ed03d1bd793308d0f55392",
        ),
        (
            b"",
            b"",
            None,
            "sha256:c3dfe4bb602668f840dfb6e509e7a054f52b8cc52fd87f6f45cfc3ae56d48c64",
        ),
    ];
    for (input, semantic, transcript, expected) in cases {
        let actual = context_fingerprint(&ContextInputs {
            input_jsonl: input,
            semantic_jsonl: semantic,
            transcript_json: transcript,
        });
        assert_eq!(
            actual.as_str(),
            expected,
            "input={input:?} semantic={semantic:?} transcript={transcript:?}"
        );
    }
}

fn parse(text: &str) -> ProjectIr {
    serde_json::from_str(text).expect("valid project.json")
}

#[test]
fn project_fingerprint_is_independent_of_formatting_and_material_key_order() {
    let literal = include_str!("fixtures/project-v2.json");
    let expected = golden().project_fingerprint();

    // Same document, compact whitespace.
    let compact =
        serde_json::to_string(&serde_json::from_str::<serde_json::Value>(literal).unwrap())
            .unwrap();
    assert_eq!(parse(&compact).project_fingerprint(), expected);

    // Same document, `materials` entries listed in a different order (BTreeMap re-sorts).
    // Swap the two non-trailing entries so the text stays valid JSON.
    let mut lines: Vec<&str> = literal.lines().collect();
    let screen = lines
        .iter()
        .position(|l| l.contains("\"m_screen\":"))
        .unwrap();
    let camera = lines
        .iter()
        .position(|l| l.contains("\"m_camera\":"))
        .unwrap();
    lines.swap(screen, camera);
    let reordered = lines.join("\n");
    assert_ne!(reordered, literal, "the swap must change the text");
    assert_eq!(parse(&reordered).project_fingerprint(), expected);
}

#[test]
fn project_fingerprint_changes_on_any_edit() {
    let base = golden().project_fingerprint();

    let mut edited_id = golden();
    edited_id.project_id = "01J-OTHER".into();
    assert_ne!(edited_id.project_fingerprint(), base);

    let mut edited_speed = golden();
    let main = edited_speed
        .tracks
        .iter_mut()
        .find(|t| t.id == "t_main")
        .unwrap();
    match &mut main.segments[0].anchor {
        lumen_ir::SegmentAnchor::Media { speed, .. } => *speed = 1.5,
        _ => unreachable!("s1 is a media segment"),
    }
    assert_ne!(edited_speed.project_fingerprint(), base);

    // Calling twice is deterministic.
    assert_eq!(golden().project_fingerprint(), base);
}

#[test]
fn context_fingerprint_distinguishes_absent_from_empty_and_every_part() {
    let base = context_fingerprint(&ContextInputs {
        input_jsonl: b"a",
        semantic_jsonl: b"b",
        transcript_json: None,
    });
    let changed_input = context_fingerprint(&ContextInputs {
        input_jsonl: b"A",
        semantic_jsonl: b"b",
        transcript_json: None,
    });
    let changed_semantic = context_fingerprint(&ContextInputs {
        input_jsonl: b"a",
        semantic_jsonl: b"B",
        transcript_json: None,
    });
    let empty_transcript = context_fingerprint(&ContextInputs {
        input_jsonl: b"a",
        semantic_jsonl: b"b",
        transcript_json: Some(b""),
    });
    assert_ne!(base, changed_input);
    assert_ne!(base, changed_semantic);
    assert_ne!(
        base, empty_transcript,
        "no transcript yet must differ from an empty transcript file"
    );
}
