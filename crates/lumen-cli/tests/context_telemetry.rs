//! Black-box CLI tests for V2-7 (`lumen context` screen terms & clicks telemetry
//! summary, password redaction, `--timeline-range` filtering, and capability flag).

mod common;

use std::collections::BTreeMap;
use std::path::Path;

use common::{SUBTITLE_ID, error_code, fixture_ir, run_lumen};
use lumen_ir::{SegmentAnchor, TimeUs, TrackKind, sha256};

const SECRET_TOP: &str = "TopSecretTokenValue99";
const SECRET_ELEMENT: &str = "MasterPasswordField88";
const SECRET_CONTAINER: &str = "VaultCredentialBox77";

fn write_telemetry_package(root: &Path, input_jsonl: &[u8], semantic_jsonl: &[u8]) {
    std::fs::create_dir_all(root.join("media")).expect("media dir");
    std::fs::create_dir_all(root.join("telemetry")).expect("telemetry dir");

    let mut ir = fixture_ir();
    for mat in ir.materials.values_mut() {
        mat.duration_us = TimeUs(5_000_000);
    }
    for track in &mut ir.tracks {
        match track.kind {
            TrackKind::MainVideo | TrackKind::Audio => {
                if let SegmentAnchor::Media { source, .. } = &mut track.segments[0].anchor {
                    *source = [TimeUs(0), TimeUs(5_000_000)];
                }
            }
            TrackKind::Subtitle => {
                if let SegmentAnchor::Derived { anchor } = &mut track.segments[0].anchor {
                    anchor.source = [TimeUs(500_000), TimeUs(1_800_000)];
                }
                if let lumen_ir::Payload::Subtitle { text, words } = &mut track.segments[0].payload
                {
                    *text = "点击部署按钮".into();
                    words.truncate(1);
                    words[0].word = "点击部署按钮".into();
                    words[0].source = [TimeUs(500_000), TimeUs(1_800_000)];
                }
            }
            TrackKind::Step => {
                if let SegmentAnchor::Derived { anchor } = &mut track.segments[0].anchor {
                    anchor.source = [TimeUs(3_200_000), TimeUs(4_500_000)];
                }
            }
            _ => {}
        }
    }

    let screen = b"fake-mp4-screen-bytes";
    let mic = b"fake-wav-mic-bytes";
    std::fs::write(
        root.join("project.json"),
        serde_json::to_vec_pretty(&ir).unwrap(),
    )
    .unwrap();
    std::fs::write(root.join("media/screen.mp4"), screen).unwrap();
    std::fs::write(root.join("media/mic.wav"), mic).unwrap();
    std::fs::write(root.join("telemetry/input.jsonl"), input_jsonl).unwrap();
    std::fs::write(root.join("telemetry/semantic.jsonl"), semantic_jsonl).unwrap();

    let mut files = BTreeMap::new();
    files.insert("media/screen.mp4".to_owned(), sha256(screen));
    files.insert("media/mic.wav".to_owned(), sha256(mic));
    files.insert("telemetry/input.jsonl".to_owned(), sha256(input_jsonl));
    files.insert(
        "telemetry/semantic.jsonl".to_owned(),
        sha256(semantic_jsonl),
    );
    let manifest = lumen_ir::Manifest {
        schema_version: 2,
        generator: lumen_ir::Generator {
            name: "lumen-cli-test".into(),
            version: "0.2.0".into(),
        },
        encoder_profile: BTreeMap::new(),
        files,
    };
    std::fs::write(
        root.join("manifest.json"),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
}

fn sample_semantic_jsonl() -> String {
    [
        serde_json::json!({
            "t_us": 1_000_000,
            "trigger": "click",
            "click_id": "clk_01",
            "u": 0.42,
            "v": 0.61,
            "tier": "named",
            "element": { "name": "DeployButton", "rect": [0.4, 0.58, 0.1, 0.06] },
            "container": { "name": "ActionBar", "rect": [0.0, 0.55, 1.0, 0.12] },
            "window": { "name": "Console", "rect": [0.0, 0.0, 1.0, 1.0] },
            "vocabulary": ["Deploy", "部署应用"]
        }),
        serde_json::json!({
            "t_us": 1_500_000,
            "trigger": "click",
            "click_id": "clk_pw_top",
            "is_password": true,
            "element": { "name": SECRET_TOP, "rect": [0.2, 0.2, 0.2, 0.05] },
            "vocabulary": [SECRET_TOP]
        }),
        serde_json::json!({
            "t_us": 2_000_000,
            "trigger": "click",
            "click_id": "clk_pw_elem",
            "element": { "name": SECRET_ELEMENT, "is_password": true, "rect": [0.2, 0.3, 0.2, 0.05] },
            "vocabulary": [SECRET_ELEMENT]
        }),
        serde_json::json!({
            "t_us": 2_200_000,
            "trigger": "click",
            "click_id": "clk_pw_container",
            "container": { "name": SECRET_CONTAINER, "is_password": true, "rect": [0.1, 0.1, 0.4, 0.4] },
            "vocabulary": [SECRET_CONTAINER]
        }),
        serde_json::json!({
            "t_us": 2_500_000,
            "trigger": "ocr_idle",
            "click_id": null,
            "element": null,
            "container": null,
            "window": null,
            "tier": "ocr",
            "u": null,
            "v": null,
            "vocabulary": ["TypeScript", "导出"]
        }),
        serde_json::json!({
            "t_us": 3_000_000,
            "trigger": "click",
            "click_id": "clk_missing",
            "element": null,
            "container": null,
            "window": null,
            "tier": "missing",
            "u": 0.1,
            "v": 0.1,
            "vocabulary": null
        }),
        serde_json::json!({
            "t_us": 3_500_000,
            "trigger": "click",
            "click_id": "clk_02",
            "u": 0.8,
            "v": 0.25,
            "tier": "named",
            "element": { "name": "Publish", "rect": [0.75, 0.2, 0.1, 0.08] },
            "container": null,
            "window": { "name": "Release", "rect": [0.0, 0.0, 1.0, 1.0] },
            "vocabulary": ["Release"]
        }),
    ]
    .iter()
    .map(serde_json::Value::to_string)
    .collect::<Vec<_>>()
    .join("\n")
        + "\n"
}

fn sample_input_jsonl() -> String {
    [
        serde_json::json!({ "t_us": 500_000, "kind": "move", "u": 0.2, "v": 0.3 }),
        serde_json::json!({ "t_us": 1_000_000, "kind": "down", "button": "left", "u": 0.42, "v": 0.61 }),
        serde_json::json!({ "t_us": 1_120_000, "kind": "up", "button": "left", "u": 0.42, "v": 0.61 }),
        serde_json::json!({ "t_us": 2_000_000, "kind": "down", "button": "left", "u": 0.25, "v": 0.32 }),
        serde_json::json!({ "t_us": 3_500_000, "kind": "down", "button": "left", "u": 0.8, "v": 0.25 }),
    ]
    .iter()
    .map(serde_json::Value::to_string)
    .collect::<Vec<_>>()
    .join("\n")
        + "\n"
}

#[test]
fn status_advertises_context_telemetry_capability() {
    let (code, json) = run_lumen(&["status"]);
    assert_eq!(code, 0);
    assert_eq!(json["data"]["capabilities"]["context_telemetry"], true);
}

#[test]
fn context_emits_screen_terms_and_clicks_and_redacts_password_records() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("proj.lumenproj");
    write_telemetry_package(
        &root,
        sample_input_jsonl().as_bytes(),
        sample_semantic_jsonl().as_bytes(),
    );

    let (code, json) = run_lumen(&["context", root.to_str().unwrap()]);
    assert_eq!(code, 0, "context must succeed: {json}");
    let raw_stdout = json.to_string();
    for secret in [SECRET_TOP, SECRET_ELEMENT, SECRET_CONTAINER] {
        assert!(
            !raw_stdout.contains(secret),
            "password-flagged token `{secret}` leaked into stdout: {raw_stdout}"
        );
    }

    let ctx = &json["data"]["context"];
    let screen_terms = ctx["screen_terms"]
        .as_array()
        .expect("screen_terms array must be present");
    assert_eq!(
        screen_terms.len(),
        3,
        "expected 2 click rows + 1 ocr_idle row"
    );
    assert_eq!(screen_terms[0]["source_us"], 1_000_000);
    assert_eq!(screen_terms[0]["timeline_us"], 1_000_000);
    let first_terms: Vec<&str> = screen_terms[0]["terms"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(serde_json::Value::as_str)
        .collect();
    assert!(first_terms.contains(&"Deploy"));
    assert!(first_terms.contains(&"DeployButton"));
    assert!(first_terms.contains(&"部署应用"));
    assert_eq!(screen_terms[1]["source_us"], 2_500_000);
    let ocr_terms: Vec<&str> = screen_terms[1]["terms"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(serde_json::Value::as_str)
        .collect();
    assert!(ocr_terms.contains(&"TypeScript"));
    assert!(ocr_terms.contains(&"导出"));

    let clicks = ctx["clicks"]
        .as_array()
        .expect("clicks array must be present");
    assert_eq!(clicks.len(), 3, "only down events count as clicks");
    assert_eq!(clicks[0]["id"], "clk_01");
    assert_eq!(clicks[0]["control_name"], "DeployButton");
    assert_eq!(clicks[0]["timeline_us"], 1_000_000);
    assert!(
        clicks[1]
            .get("control_name")
            .is_none_or(serde_json::Value::is_null),
        "password-flagged click must not carry control_name: {}",
        clicks[1]
    );
    assert_eq!(clicks[2]["id"], "clk_02");
    assert_eq!(clicks[2]["control_name"], "Publish");
}

#[test]
fn context_timeline_range_filters_items_screen_terms_and_clicks_and_rejects_bad_ranges() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("proj.lumenproj");
    write_telemetry_package(
        &root,
        sample_input_jsonl().as_bytes(),
        sample_semantic_jsonl().as_bytes(),
    );

    let (code, json) = run_lumen(&[
        "context",
        root.to_str().unwrap(),
        "--timeline-range",
        "800000:2600000",
    ]);
    assert_eq!(code, 0, "filtered context must succeed: {json}");
    let ctx = &json["data"]["context"];
    let items = ctx["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "only subtitle u1 overlaps 0.8s..=2.6s");
    assert_eq!(items[0]["segment_id"], SUBTITLE_ID);

    let screen_terms = ctx["screen_terms"].as_array().unwrap();
    assert_eq!(
        screen_terms.len(),
        2,
        "clk_01 + ocr_idle inside 0.8s..=2.6s"
    );
    assert_eq!(screen_terms[0]["timeline_us"], 1_000_000);
    assert_eq!(screen_terms[1]["timeline_us"], 2_500_000);

    let clicks = ctx["clicks"].as_array().unwrap();
    assert_eq!(clicks.len(), 2, "clicks at 1.0s and 2.0s inside range");
    assert_eq!(clicks[0]["id"], "clk_01");
    assert_eq!(clicks[1]["source_us"], 2_000_000);

    for bad in ["200:100", "abc:100", "100", "100:200:300", ":100", "100:"] {
        let (code, err) = run_lumen(&["context", root.to_str().unwrap(), "--timeline-range", bad]);
        assert_eq!(code, 1, "malformed range `{bad}` must fail");
        assert_eq!(error_code(&err), "INVALID_ARGUMENT", "bad range `{bad}`");
    }
}

#[test]
fn context_with_empty_telemetry_succeeds_and_omits_empty_summaries() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("proj.lumenproj");
    write_telemetry_package(&root, b"", b"");

    let (code, json) = run_lumen(&["context", root.to_str().unwrap()]);
    assert_eq!(code, 0, "empty telemetry must succeed: {json}");
    let ctx = &json["data"]["context"];
    assert!(ctx.get("screen_terms").is_none());
    assert!(ctx.get("clicks").is_none());
}

#[test]
fn context_redacts_out_of_order_same_timestamp_lines_before_password_flag() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("proj.lumenproj");
    let semantic = [
        serde_json::json!({
            "t_us": 1_800_000,
            "click_id": "clk_shared",
            "element": { "name": "LeakedControlName66" },
            "vocabulary": ["LeakedTerm66"]
        }),
        serde_json::json!({
            "t_us": 1_800_000,
            "click_id": "clk_pw_late",
            "is_password": true,
            "element": { "name": "ActualPassword66" },
            "vocabulary": ["ActualPassword66"]
        }),
    ]
    .iter()
    .map(serde_json::Value::to_string)
    .collect::<Vec<_>>()
    .join("\n")
        + "\n";
    let input = serde_json::json!({
        "t_us": 1_800_000, "kind": "down", "id": "clk_shared", "u": 0.3, "v": 0.4
    })
    .to_string()
        + "\n";
    write_telemetry_package(&root, input.as_bytes(), semantic.as_bytes());

    let (code, json) = run_lumen(&["context", root.to_str().unwrap()]);
    assert_eq!(code, 0, "context must succeed: {json}");
    let out = json.to_string();
    assert!(!out.contains("LeakedControlName66"), "term leaked: {out}");
    assert!(!out.contains("LeakedTerm66"), "vocab leaked: {out}");
    assert!(!out.contains("ActualPassword66"), "pw leaked: {out}");
    let click = &json["data"]["context"]["clicks"][0];
    assert!(
        click
            .get("control_name")
            .is_none_or(serde_json::Value::is_null)
    );
}

#[test]
fn context_tolerates_corrupt_utf8_byte_and_rejects_uppercase_cache_path() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("proj.lumenproj");
    let mut sem =
        b"{\"t_us\":1000000,\"element\":{\"name\":\"ValidSem\"},\"vocabulary\":[\"KeepMe\"]}\n"
            .to_vec();
    sem.extend_from_slice(&[0xff, 0x0a]);
    let mut inp =
        b"{\"t_us\":1000000,\"kind\":\"down\",\"id\":\"clk_ok\",\"u\":0.2,\"v\":0.3}\n".to_vec();
    inp.extend_from_slice(&[0xfe, 0x0a]);
    write_telemetry_package(&root, &inp, &sem);

    let (code, json) = run_lumen(&["context", root.to_str().unwrap()]);
    assert_eq!(code, 0, "corrupt UTF-8 must not drop valid lines: {json}");
    let terms = json["data"]["context"]["screen_terms"].as_array().unwrap();
    assert_eq!(terms.len(), 1);
    assert!(terms[0]["terms"].to_string().contains("KeepMe"));
    let clicks = json["data"]["context"]["clicks"].as_array().unwrap();
    assert_eq!(clicks.len(), 1);
    assert_eq!(clicks[0]["control_name"], "ValidSem");

    let mut ir = fixture_ir();
    ir.telemetry.semantic = ".CACHE/secret.jsonl".into();
    let secret = b"{\"t_us\":1000000}\n";
    std::fs::create_dir_all(root.join(".CACHE")).unwrap();
    std::fs::write(root.join(".CACHE/secret.jsonl"), secret).unwrap();
    let mpath = root.join("manifest.json");
    let mut manifest: lumen_ir::Manifest =
        serde_json::from_slice(&std::fs::read(&mpath).unwrap()).unwrap();
    manifest
        .files
        .insert(".CACHE/secret.jsonl".into(), sha256(secret));
    std::fs::write(&mpath, serde_json::to_vec_pretty(&manifest).unwrap()).unwrap();
    std::fs::write(
        root.join("project.json"),
        serde_json::to_vec_pretty(&ir).unwrap(),
    )
    .unwrap();
    let (code, err) = run_lumen(&["context", root.to_str().unwrap()]);
    assert_eq!((code, error_code(&err)), (1, "UNSAFE_PATH"));
}
