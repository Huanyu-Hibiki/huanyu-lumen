//! Package fixtures shared by the `open_and_verify` fault-injection tests.
#![allow(dead_code)]

use std::collections::BTreeMap;

use lumen_ir::{
    Fingerprint, Generator, Manifest, MemProjectStore, ProjectIr, ProjectStore, TimeUs,
};

pub const INPUT: &[u8] = b"{\"t_us\":1000,\"kind\":\"move\",\"u\":0.5,\"v\":0.5}\n";
pub const SEMANTIC: &[u8] = b"";
pub const SCREEN_MP4: &[u8] = b"\0\0\0\x18ftypisom\x00\x00\x02\x00isomiso2fake-bytes";
pub const CAMERA_MP4: &[u8] = b"camera-placeholder-bytes";
pub const MIC_WAV: &[u8] = b"RIFF....WAVEfake";
pub const TRANSCRIPT: &[u8] = b"{\"segments\":[]}";
pub const READ_ONLY: [&str; 6] = [
    "media/screen-000.mp4",
    "media/camera.mp4",
    "media/mic.wav",
    "telemetry/input.jsonl",
    "telemetry/semantic.jsonl",
    "transcript/raw.json",
];

pub fn sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("sha256:{:x}", Sha256::digest(bytes))
}

pub fn fp(hex: &str) -> Fingerprint {
    serde_json::from_str(&format!("\"{hex}\"")).unwrap()
}

/// The golden IR with media durations capped at 30s and a transcript file that exists.
pub fn project_json() -> Vec<u8> {
    let mut ir = super::golden();
    ir.materials.get_mut("m_mic").unwrap().duration_us = TimeUs(30_000_000);
    serde_json::to_vec_pretty(&ir).unwrap()
}

/// A manifest that hashes exactly the read-only files present in `store`.
pub fn manifest_json(store: &MemProjectStore) -> Vec<u8> {
    let mut files = BTreeMap::new();
    for path in READ_ONLY {
        let digest: Fingerprint =
            serde_json::from_str(&format!("\"{}\"", sha256(&store.read(path).unwrap()))).unwrap();
        files.insert(path.to_owned(), digest);
    }
    manifest_with(files)
}

pub fn manifest_with(files: BTreeMap<String, Fingerprint>) -> Vec<u8> {
    serde_json::to_vec_pretty(&Manifest {
        schema_version: 2,
        generator: Generator {
            name: "test".into(),
            version: "0".into(),
        },
        encoder_profile: BTreeMap::new(),
        files,
    })
    .unwrap()
}

/// Builds a valid package whose manifest hashes match every read-only file.
pub fn valid_store() -> MemProjectStore {
    let mut store = MemProjectStore::new();
    store
        .insert("project.json", project_json())
        .insert("media/screen-000.mp4", SCREEN_MP4)
        .insert("media/camera.mp4", CAMERA_MP4)
        .insert("media/mic.wav", MIC_WAV)
        .insert("telemetry/input.jsonl", INPUT)
        .insert("telemetry/semantic.jsonl", SEMANTIC)
        .insert("transcript/raw.json", TRANSCRIPT);
    let manifest = manifest_json(&store);
    store.insert("manifest.json", manifest);
    store
}

pub fn rewrite_manifest(store: &mut MemProjectStore, edit: impl FnOnce(&mut Manifest)) {
    let manifest: Manifest = serde_json::from_slice(&store.read("manifest.json").unwrap()).unwrap();
    let mut manifest = manifest;
    edit(&mut manifest);
    store.insert(
        "manifest.json",
        serde_json::to_vec_pretty(&manifest).unwrap(),
    );
}

/// A valid package whose `project.json` has been edited by `edit`.
pub fn with_ir(edit: impl FnOnce(&mut ProjectIr)) -> MemProjectStore {
    let mut store = valid_store();
    let mut ir: ProjectIr = serde_json::from_slice(&project_json()).unwrap();
    edit(&mut ir);
    store.insert("project.json", serde_json::to_vec_pretty(&ir).unwrap());
    store
}

pub fn edit_screen_rel_path(store: &mut MemProjectStore, rel_path: &str) {
    let mut ir: ProjectIr = serde_json::from_slice(&project_json()).unwrap();
    ir.materials.get_mut("m_screen").unwrap().rel_path = rel_path.into();
    store.insert("project.json", serde_json::to_vec_pretty(&ir).unwrap());
}
