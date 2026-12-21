//! Project IR v2 golden contract. Truth source: the architecture design §5.2 literal
//! `project.json`, copied byte-for-byte into `fixtures/project-v2.json`.

use lumen_ir::{ProjectIr, SCHEMA_VERSION};
use serde_json::Value;

pub fn literal() -> &'static str {
    include_str!("fixtures/project-v2.json")
}

pub fn golden() -> ProjectIr {
    serde_json::from_str(literal())
        .expect("architecture §5.2 literal project.json must deserialize")
}

#[test]
fn full_section_5_2_project_json_deserializes_as_v2() {
    let ir = golden();
    assert_eq!(ir.schema_version, SCHEMA_VERSION);
    assert_eq!(ir.tracks.len(), 6);
}

/// Every key path in a serialized project, e.g. `tracks[3].segments[0].payload.easing_in_us`.
fn key_paths(value: &Value, prefix: &str, out: &mut Vec<(String, Value)>) {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                let path = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                out.push((path.clone(), child.clone()));
                key_paths(child, &path, out);
            }
        }
        Value::Array(items) => {
            for (idx, child) in items.iter().enumerate() {
                key_paths(child, &format!("{prefix}[{idx}]"), out);
            }
        }
        _ => {}
    }
}

fn flattened(value: &Value) -> std::collections::BTreeMap<String, Value> {
    let mut out = Vec::new();
    key_paths(value, "", &mut out);
    out.into_iter().collect()
}

/// The model must be lossless: serializing what we parsed and parsing it again has to
/// equal the design document. Catches dropped, renamed or added fields.
#[test]
fn round_trip_through_the_model_equals_the_design_document() {
    let ir = golden();
    let text = serde_json::to_string(&ir).expect("ProjectIr serializes");
    let round_trip: Value = serde_json::from_str(&text).expect("serialized IR is valid JSON");
    let expected: Value = serde_json::from_str(literal()).expect("literal is valid JSON");

    let actual_map = flattened(&round_trip);
    let expected_map = flattened(&expected);
    let diffs: Vec<String> = expected_map
        .keys()
        .chain(actual_map.keys())
        .filter(|k| actual_map.get(*k) != expected_map.get(*k))
        .take(12)
        .map(|k| {
            format!(
                "  {k}: model={} literal={}",
                actual_map
                    .get(k)
                    .map(Value::to_string)
                    .unwrap_or_else(|| "<absent>".into()),
                expected_map
                    .get(k)
                    .map(Value::to_string)
                    .unwrap_or_else(|| "<absent>".into())
            )
        })
        .collect();
    assert!(
        diffs.is_empty(),
        "round trip diverges from §5.2:\n{}",
        diffs.join("\n")
    );
}

#[test]
fn serialized_project_has_only_integer_microsecond_time_fields() {
    let value = serde_json::to_value(golden()).expect("ProjectIr serializes");
    let mut paths = Vec::new();
    key_paths(&value, "", &mut paths);
    assert!(
        paths.len() > 50,
        "sanity: the walk must have visited the document"
    );

    for (path, child) in &paths {
        let key = path.rsplit(['.', '[']).next().unwrap_or(path);
        assert!(
            !key.ends_with("_ms") && !key.ends_with("_sec") && !key.ends_with("_secs"),
            "millisecond/second field leaked into the IR: {path}"
        );
        assert_ne!(
            key, "target",
            "timeline `target` coordinate must never be persisted: {path}"
        );
        if key.ends_with("_us") {
            assert!(
                child.is_i64() || child.is_u64(),
                "time field {path} must be an integer microsecond count, got {child}"
            );
        }
        if key == "source" {
            let Some(items) = child.as_array() else {
                panic!("{path}: source must be a 2-element array, got {child}");
            };
            let [a, b] = items.as_slice() else {
                panic!("{path}: source must have exactly 2 bounds, got {child}");
            };
            assert!(
                (a.is_i64() || a.is_u64()) && (b.is_i64() || b.is_u64()),
                "{path}: source bounds must be integers, got {child}"
            );
        }
    }
}

#[test]
fn timeline_anchor_kind_is_rejected_at_the_type_level() {
    // The invariant "never persist timeline coordinates" is enforced by the single-variant
    // AnchorKind: a `target`-style anchor cannot even be parsed.
    let injected = literal().replacen(
        r#""anchor": { "kind": "source", "material_id": "m_screen", "source": [2000000, 6000000] }"#,
        r#""anchor": { "kind": "timeline", "material_id": "m_screen", "source": [2000000, 6000000] }"#,
        1,
    );
    assert_ne!(
        injected,
        literal(),
        "injection must have changed the document"
    );
    assert!(serde_json::from_str::<ProjectIr>(&injected).is_err());
}

#[test]
fn unknown_top_level_field_is_rejected_not_dropped() {
    let injected = literal().replacen(
        "{\n  \"schema_version\": 2,",
        "{\n  \"schema_version\": 2,\n  \"easing_ms\": 1,",
        1,
    );
    assert_ne!(
        injected,
        literal(),
        "injection must have changed the document"
    );
    assert!(serde_json::from_str::<ProjectIr>(&injected).is_err());
}
