//! `ProjectPackage::open_and_verify` by fault injection (plan M0-3 seam: missing file,
//! tampered SHA-256, backslash path, out-of-bounds timestamps all rejected).
//! Path safety and timestamp bounds live in `package_paths_bounds.rs`.

mod common;

use common::package::*;
use lumen_ir::{
    DirProjectStore, MemProjectStore, PackageError, ProjectIr, ProjectPackage, ProjectStore,
    StoreError,
};
use tempfile::TempDir;

// ---- happy path -------------------------------------------------------------------

#[test]
fn valid_package_opens_with_manifest_and_loaded_inputs() {
    let store = valid_store();
    let pkg = ProjectPackage::open_and_verify(&store).unwrap();
    assert_eq!(pkg.manifest.schema_version, 2);
    assert_eq!(pkg.manifest.files.len(), 6);
    assert_eq!(
        pkg.project.ir,
        serde_json::from_slice::<ProjectIr>(&project_json()).unwrap()
    );
    assert_eq!(pkg.project.input_jsonl, INPUT);
    assert_eq!(pkg.project.transcript_json.as_deref(), Some(TRANSCRIPT));
}

// ---- plan M0-3: missing file / tampered hash ---------------------------------------

#[test]
fn missing_file_is_reported_by_path() {
    let mut store = valid_store();
    store.remove("media/camera.mp4");
    assert!(matches!(
        ProjectPackage::open_and_verify(&store),
        Err(PackageError::MissingFile { path }) if path == "media/camera.mp4"
    ));
}

#[test]
fn tampered_sha256_is_rejected_with_both_digests() {
    let mut store = valid_store();
    let tampered = fp(&sha256(b"evil"));
    rewrite_manifest(&mut store, |m| {
        m.files
            .insert("media/screen-000.mp4".into(), tampered.clone());
    });
    match ProjectPackage::open_and_verify(&store) {
        Err(PackageError::HashMismatch {
            path,
            expected,
            actual,
        }) => {
            assert_eq!(path, "media/screen-000.mp4");
            assert_eq!(expected, tampered);
            assert_eq!(actual.as_str(), sha256(SCREEN_MP4));
        }
        other => panic!("expected HashMismatch, got {other:?}"),
    }
}

// ---- manifest coverage ----------------------------------------------------------------

#[test]
fn inputs_referenced_by_the_ir_must_be_listed_and_hashed() {
    let mut store = valid_store();
    rewrite_manifest(&mut store, |m| {
        m.files.remove("telemetry/input.jsonl");
    });
    assert!(matches!(
        ProjectPackage::open_and_verify(&store),
        Err(PackageError::UnlistedInput { path }) if path == "telemetry/input.jsonl"
    ));
}

#[test]
fn transcript_is_optional_but_must_be_consistent_with_the_manifest() {
    // Listed in the manifest but absent on disk: missing.
    let mut store = valid_store();
    store.remove("transcript/raw.json");
    assert!(matches!(
        ProjectPackage::open_and_verify(&store),
        Err(PackageError::MissingFile { path }) if path == "transcript/raw.json"
    ));

    // Present on disk but not listed: unlisted input.
    let mut store = valid_store();
    rewrite_manifest(&mut store, |m| {
        m.files.remove("transcript/raw.json");
    });
    assert!(matches!(
        ProjectPackage::open_and_verify(&store),
        Err(PackageError::UnlistedInput { path }) if path == "transcript/raw.json"
    ));

    // Absent everywhere: fine, the project simply has no transcript yet.
    let mut store = valid_store();
    rewrite_manifest(&mut store, |m| {
        m.files.remove("transcript/raw.json");
    });
    store.remove("transcript/raw.json");
    let pkg = ProjectPackage::open_and_verify(&store).unwrap();
    assert_eq!(pkg.project.transcript_json, None);
}

#[test]
fn unsupported_manifest_schema_is_rejected_explicitly() {
    let mut store = valid_store();
    rewrite_manifest(&mut store, |m| m.schema_version = 99);
    assert!(matches!(
        ProjectPackage::open_and_verify(&store),
        Err(PackageError::UnsupportedSchema {
            found: 99,
            supported: 2
        })
    ));
}

#[test]
fn missing_or_corrupt_manifest_is_a_store_error() {
    let mut store = valid_store();
    store.remove("manifest.json");
    assert!(matches!(
        ProjectPackage::open_and_verify(&store),
        Err(PackageError::Store(StoreError::NotFound { path })) if path == "manifest.json"
    ));
    let mut store = valid_store();
    store.insert("manifest.json", "{ not json");
    assert!(matches!(
        ProjectPackage::open_and_verify(&store),
        Err(PackageError::Store(StoreError::Parse { .. }))
    ));
}

#[test]
fn extra_manifest_entries_are_verified_but_not_required_by_the_ir() {
    // An orphaned media file (material deleted in a later edit) is still hash-checked.
    let mut store = valid_store();
    store.insert("media/old-take.mp4", b"old");
    rewrite_manifest(&mut store, |m| {
        m.files
            .insert("media/old-take.mp4".into(), fp(&sha256(b"old")));
    });
    assert!(ProjectPackage::open_and_verify(&store).is_ok());

    let mut tampered = store.clone();
    tampered.insert("media/old-take.mp4", b"old-but-tampered");
    assert!(matches!(
        ProjectPackage::open_and_verify(&tampered),
        Err(PackageError::HashMismatch { path, .. }) if path == "media/old-take.mp4"
    ));
}

#[test]
fn cache_directory_is_never_part_of_package_integrity() {
    let mut store = valid_store();
    store.insert(".cache/thumbnails.bin", b"derived");
    rewrite_manifest(&mut store, |m| {
        m.files
            .insert(".cache/thumbnails.bin".into(), fp(&sha256(b"derived")));
    });
    assert!(matches!(
        ProjectPackage::open_and_verify(&store),
        Err(PackageError::UnsafePath { path, .. }) if path == ".cache/thumbnails.bin"
    ));
}

// ---- real files on disk ----------------------------------------------------------------

#[test]
fn dir_store_verifies_real_files_and_detects_a_flipped_byte() {
    let dir: TempDir = tempfile::tempdir().unwrap();
    let mut store = DirProjectStore::open(dir.path());
    let files: [(&str, &[u8]); 7] = [
        ("project.json", &project_json()),
        ("media/screen-000.mp4", SCREEN_MP4),
        ("media/camera.mp4", CAMERA_MP4),
        ("media/mic.wav", MIC_WAV),
        ("telemetry/input.jsonl", INPUT),
        ("telemetry/semantic.jsonl", SEMANTIC),
        ("transcript/raw.json", TRANSCRIPT),
    ];
    for (path, bytes) in files {
        store.write_atomic(path, bytes).unwrap();
    }
    // Build the manifest from what is on disk, then store it.
    let mut mem = MemProjectStore::new();
    for path in READ_ONLY {
        mem.insert(path, store.read(path).unwrap());
    }
    store
        .write_atomic("manifest.json", &manifest_json(&mem))
        .unwrap();
    assert!(ProjectPackage::open_and_verify(&store).is_ok());

    // Flip one byte inside the screen media: hash mismatch on disk.
    let path = dir.path().join("media/screen-000.mp4");
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[20] ^= 0xFF;
    std::fs::write(&path, &bytes).unwrap();
    assert!(matches!(
        ProjectPackage::open_and_verify(&store),
        Err(PackageError::HashMismatch { path, .. }) if path == "media/screen-000.mp4"
    ));
}

#[test]
fn persist_semantic_updates_manifest_and_context_fingerprint() {
    let mut store = valid_store();
    let before = ProjectPackage::open_and_verify(&store).unwrap();
    let old_fp = before.project.context_fingerprint();

    let enriched = concat!(
        r#"{"t_us":100,"tier":"ocr","trigger":"ocr_idle","vocabulary":["Export","Settings"]}"#,
        "\n"
    )
    .as_bytes();
    let new_fp = ProjectPackage::persist_semantic(&mut store, "telemetry/semantic.jsonl", enriched)
        .expect("persist_semantic succeeds");
    assert_ne!(new_fp, old_fp);

    let after = ProjectPackage::open_and_verify(&store).expect("package verifies after update");
    assert_eq!(after.project.context_fingerprint(), new_fp);
    assert_eq!(
        after.manifest.files["telemetry/semantic.jsonl"].as_str(),
        sha256(enriched)
    );
}

// ---- concurrent manifest read-modify-write (2026-12-24 review Must Fix) ----------

/// Writes a complete valid package to `root` on disk (real `DirProjectStore` path).
fn seed_dir_package(root: &std::path::Path) {
    let mut store = DirProjectStore::open(root);
    let files: [(&str, &[u8]); 7] = [
        ("project.json", &project_json()),
        ("media/screen-000.mp4", SCREEN_MP4),
        ("media/camera.mp4", CAMERA_MP4),
        ("media/mic.wav", MIC_WAV),
        ("telemetry/input.jsonl", INPUT),
        ("telemetry/semantic.jsonl", SEMANTIC),
        ("transcript/raw.json", TRANSCRIPT),
    ];
    for (path, bytes) in files {
        store.write_atomic(path, bytes).unwrap();
    }
    let mut mem = MemProjectStore::new();
    for path in READ_ONLY {
        mem.insert(path, store.read(path).unwrap());
    }
    store
        .write_atomic("manifest.json", &manifest_json(&mem))
        .unwrap();
}

/// Idle OCR (`persist_semantic`) and ASR (`persist_transcript`) run on different
/// threads after recording stops. Both rewrite `manifest.json`; an interleaved
/// read-modify-write loses one file's SHA-256 entry and makes the package
/// unopenable (`HashMismatch`). A concurrent `open_and_verify` must never observe
/// the half-written state between the two atomic writes either.
#[test]
fn concurrent_persists_and_verifies_never_corrupt_the_manifest() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    let dir = tempfile::tempdir().unwrap();
    seed_dir_package(dir.path());
    let root = dir.path().to_path_buf();

    let stop_reader = Arc::new(AtomicBool::new(false));
    let reader_mismatches = Arc::new(AtomicUsize::new(0));
    let reader = {
        let root = root.clone();
        let stop = stop_reader.clone();
        let count = reader_mismatches.clone();
        std::thread::spawn(move || {
            let store = DirProjectStore::open(&root);
            while !stop.load(Ordering::Acquire) {
                if matches!(
                    ProjectPackage::open_and_verify(&store),
                    Err(PackageError::HashMismatch { .. })
                ) {
                    count.fetch_add(1, Ordering::AcqRel);
                }
                // Yield the integrity lock so the writers are not starved.
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        })
    };

    let mut writer_mismatches = 0usize;
    for round in 0..200u32 {
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let semantic = {
            let root = root.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                let mut store = DirProjectStore::open(&root);
                barrier.wait();
                ProjectPackage::persist_semantic(
                    &mut store,
                    "telemetry/semantic.jsonl",
                    format!("{{\"round\":{round},\"tier\":\"ocr\"}}\n").as_bytes(),
                )
            })
        };
        let transcript = {
            let root = root.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                let mut store = DirProjectStore::open(&root);
                barrier.wait();
                ProjectPackage::persist_transcript(
                    &mut store,
                    "transcript/raw.json",
                    format!("{{\"round\":{round}}}").as_bytes(),
                )
            })
        };
        semantic.join().unwrap().unwrap();
        transcript.join().unwrap().unwrap();
        let store = DirProjectStore::open(&root);
        match ProjectPackage::open_and_verify(&store) {
            Ok(pkg) => {
                assert_eq!(
                    pkg.manifest.files.len(),
                    READ_ONLY.len(),
                    "round {round}: manifest entries lost"
                );
            }
            Err(PackageError::HashMismatch { path, .. }) => {
                eprintln!("[concurrent-persist] round {round}: HashMismatch on {path}");
                writer_mismatches += 1;
            }
            Err(e) => panic!("round {round}: unexpected error {e:?}"),
        }
    }
    stop_reader.store(true, Ordering::Release);
    reader.join().unwrap();
    assert_eq!(
        writer_mismatches, 0,
        "concurrent persists lost manifest entries"
    );
    assert_eq!(
        reader_mismatches.load(Ordering::Acquire),
        0,
        "open_and_verify observed a half-written package"
    );
}
