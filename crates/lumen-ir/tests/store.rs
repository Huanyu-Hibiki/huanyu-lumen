//! `ProjectStore` contract (architecture §3 seam). The in-memory and on-disk adapters
//! must behave identically: same parse, same errors, same context fingerprint.
//! Fixture: `fixtures/project-v2.json`; telemetry vectors reuse the Python-computed
//! digests from `tests/fingerprint.rs`.

mod common;

use common::golden;
use lumen_ir::{DirProjectStore, EditorSession, MemProjectStore, ProjectStore, StoreError};
use tempfile::TempDir;

const PROJECT_JSON: &str = include_str!("fixtures/project-v2.json");
const INPUT: &[u8] = b"{\"t\":1}\n";
const SEMANTIC: &[u8] = b"";
/// Python hashlib vector for (input=`{"t":1}\n`, semantic=empty, no transcript).
const CTX_NO_TRANSCRIPT: &str =
    "sha256:dd860e588835af19658d004d3d9966ef3a1cc9bc4c4195fc204f798bc10acb91";
/// Python hashlib vector for (input=`{"t":1}\n`, semantic=empty, transcript=`{"words":[]}`).
const CTX_WITH_TRANSCRIPT: &str =
    "sha256:b00b931011ef9dd60b484dfa7e9f3e80bb3d047987d03e30834ebcdf57105d48";

fn mem_with_golden() -> MemProjectStore {
    let mut store = MemProjectStore::new();
    store.insert("project.json", PROJECT_JSON);
    store.insert("telemetry/input.jsonl", INPUT);
    store.insert("telemetry/semantic.jsonl", SEMANTIC);
    store
}

fn dir_with_golden() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("telemetry")).unwrap();
    std::fs::write(dir.path().join("project.json"), PROJECT_JSON).unwrap();
    std::fs::write(dir.path().join("telemetry/input.jsonl"), INPUT).unwrap();
    std::fs::write(dir.path().join("telemetry/semantic.jsonl"), SEMANTIC).unwrap();
    dir
}

#[test]
fn mem_store_loads_ir_and_computes_context_fingerprint_from_raw_inputs() {
    let store = mem_with_golden();
    let loaded = store.load().unwrap();
    assert_eq!(loaded.ir, golden());
    assert_eq!(loaded.context_fingerprint().as_str(), CTX_NO_TRANSCRIPT);

    // A transcript file, once present, changes the context fingerprint.
    let mut store = store;
    store.insert("transcript/raw.json", b"{\"words\":[]}");
    let loaded = store.load().unwrap();
    assert_eq!(loaded.context_fingerprint().as_str(), CTX_WITH_TRANSCRIPT);
}

#[test]
fn mem_store_round_trips_an_edited_ir() {
    let mut store = mem_with_golden();
    let mut session = EditorSession::new(store.load().unwrap().ir);
    session
        .commit(serde_json::from_str(
            r#"{"policy":"proposal","summary":"split","commands":[{"kind":"split_main_at","timeline_us":7000000}]}"#,
        )
        .unwrap())
        .unwrap();
    session.accept_proposal().unwrap();
    store.save(session.ir()).unwrap();

    let reloaded = store.load().unwrap();
    assert_eq!(reloaded.ir, *session.ir());
    assert_eq!(
        reloaded.ir.project_fingerprint(),
        session.project_fingerprint()
    );
    assert_eq!(
        reloaded.context_fingerprint().as_str(),
        CTX_NO_TRANSCRIPT,
        "inputs untouched by save"
    );
}

#[test]
fn mem_store_reports_missing_and_malformed_files_by_path() {
    let empty = MemProjectStore::new();
    assert!(matches!(empty.load(), Err(StoreError::NotFound { path }) if path == "project.json"));

    let mut store = mem_with_golden();
    store.insert("project.json", "{ not json");
    assert!(matches!(store.load(), Err(StoreError::Parse { path, .. }) if path == "project.json"));

    // A telemetry file named by the IR but absent on disk is reported by its path.
    let mut store = mem_with_golden();
    let mut ir = golden();
    ir.telemetry.semantic = "telemetry/gone.jsonl".into();
    store.insert("project.json", serde_json::to_vec(&ir).unwrap());
    assert!(
        matches!(store.load(), Err(StoreError::NotFound { path }) if path == "telemetry/gone.jsonl")
    );
}

#[test]
fn dir_store_matches_mem_store_and_writes_atomically() {
    let dir = dir_with_golden();
    let mut store = DirProjectStore::open(dir.path());
    let loaded = store.load().unwrap();
    assert_eq!(loaded.ir, golden());
    assert_eq!(loaded.context_fingerprint().as_str(), CTX_NO_TRANSCRIPT);

    let mut session = EditorSession::new(loaded.ir);
    session
        .commit(serde_json::from_str(
            r#"{"policy":"proposal","summary":"split","commands":[{"kind":"split_main_at","timeline_us":7000000}]}"#,
        )
        .unwrap())
        .unwrap();
    session.accept_proposal().unwrap();
    store.save(session.ir()).unwrap();

    // The file on disk is the new IR and parses back to the same fingerprint.
    let on_disk = std::fs::read_to_string(dir.path().join("project.json")).unwrap();
    let parsed: lumen_ir::ProjectIr = serde_json::from_str(&on_disk).unwrap();
    assert_eq!(parsed.project_fingerprint(), session.project_fingerprint());
    assert_eq!(store.load().unwrap().ir, *session.ir());

    // Atomic write leaves no temporary sibling behind.
    let leftovers: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("project.json.tmp"))
        .collect();
    assert!(leftovers.is_empty(), "temp files left: {leftovers:?}");
}

#[test]
fn dir_store_reports_missing_files_by_relative_path() {
    let dir = tempfile::tempdir().unwrap();
    let store = DirProjectStore::open(dir.path());
    assert!(matches!(store.load(), Err(StoreError::NotFound { path }) if path == "project.json"));
    assert!(
        matches!(store.read("telemetry/input.jsonl"), Err(StoreError::NotFound { path }) if path == "telemetry/input.jsonl")
    );

    // A stray temp file from a crashed save never shadows the real file.
    std::fs::write(dir.path().join("project.json.tmp-999"), "garbage").unwrap();
    assert!(matches!(store.load(), Err(StoreError::NotFound { .. })));
}

#[test]
fn dir_store_save_creates_missing_parent_directories() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = DirProjectStore::open(dir.path().join("nested/Demo.lumenproj"));
    store.save(&golden()).unwrap();
    assert!(
        dir.path()
            .join("nested/Demo.lumenproj/project.json")
            .is_file()
    );
}
