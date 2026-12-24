//! `.lumenproj` v2 package verification (architecture §5.1, decision I3).
//!
//! The manifest lists every *read-only input* (media, telemetry, transcript) with its
//! SHA-256. `project.json` is covered by `project_fingerprint` instead, so edits never
//! need to rewrite the manifest. `.cache/` is disposable and never verified.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::fingerprint::{ContextInputs, Fingerprint, context_fingerprint, sha256};
use crate::model::{Material, ProjectIr, SCHEMA_VERSION, SegmentAnchor};
use crate::store::{ProjectStore, StoreError, StoredProject};
use crate::time::TimeUs;

/// Name and version of the tool that wrote the package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Generator {
    pub name: String,
    pub version: String,
}

/// `manifest.json` (v2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema_version: u32,
    pub generator: Generator,
    /// Free-form encoder facts (video codec, GOP length, audio format, ...) so readers can
    /// explain driver-dependent bitstream differences.
    pub encoder_profile: BTreeMap<String, String>,
    /// SHA-256 of every read-only file, keyed by `/`-separated relative path.
    pub files: BTreeMap<String, Fingerprint>,
}

/// A verified package: the manifest plus the loaded project and its read-only inputs.
#[derive(Debug)]
pub struct ProjectPackage {
    pub manifest: Manifest,
    pub project: StoredProject,
}

/// Every reason [`ProjectPackage::open_and_verify`] can refuse a package.
#[derive(Debug)]
pub enum PackageError {
    Store(StoreError),
    UnsupportedSchema {
        found: u32,
        supported: u32,
    },
    UnsafePath {
        path: String,
        reason: &'static str,
    },
    MissingFile {
        path: String,
    },
    HashMismatch {
        path: String,
        expected: Fingerprint,
        actual: Fingerprint,
    },
    UnlistedInput {
        path: String,
    },
    UnknownMaterial {
        material_id: String,
        segment_id: String,
    },
    /// `segment_id` is a segment ID, or the material ID for material-level bounds.
    TimestampOutOfBounds {
        segment_id: String,
        reason: &'static str,
    },
}

impl fmt::Display for PackageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PackageError::Store(e) => write!(f, "{e}"),
            PackageError::UnsupportedSchema { found, supported } => {
                write!(
                    f,
                    "manifest schema_version {found} is not supported (expected {supported})"
                )
            }
            PackageError::UnsafePath { path, reason } => {
                write!(f, "unsafe path `{path}`: {reason}")
            }
            PackageError::MissingFile { path } => {
                write!(f, "{path}: listed in manifest but missing")
            }
            PackageError::HashMismatch {
                path,
                expected,
                actual,
            } => {
                write!(
                    f,
                    "{path}: SHA-256 mismatch, expected {expected}, actual {actual}"
                )
            }
            PackageError::UnlistedInput { path } => {
                write!(f, "{path}: read-only input is not listed in the manifest")
            }
            PackageError::UnknownMaterial {
                material_id,
                segment_id,
            } => {
                write!(
                    f,
                    "segment `{segment_id}` references unknown material `{material_id}`"
                )
            }
            PackageError::TimestampOutOfBounds { segment_id, reason } => {
                write!(f, "segment `{segment_id}`: {reason}")
            }
        }
    }
}

impl std::error::Error for PackageError {}

impl From<StoreError> for PackageError {
    fn from(e: StoreError) -> Self {
        PackageError::Store(e)
    }
}

impl ProjectPackage {
    /// Reads and fully verifies a package through `store`:
    ///
    /// 1. `manifest.json` parses and declares a supported `schema_version`;
    /// 2. every relative path in the IR and the manifest is `/`-separated, relative and
    ///    free of `..` / drive prefixes, so the package opens on any OS;
    /// 3. every segment range and anchor lies inside its material; materials have
    ///    non-negative duration and origin;
    /// 4. every read-only input the IR references is listed in the manifest;
    /// 5. every listed file exists and hashes to its recorded SHA-256.
    pub fn open_and_verify(store: &dyn ProjectStore) -> Result<Self, PackageError> {
        let _integrity = crate::package_lock::lock_package_integrity();
        let manifest: Manifest =
            serde_json::from_slice(&store.read("manifest.json")?).map_err(|source| {
                PackageError::Store(StoreError::Parse {
                    path: "manifest.json".into(),
                    source,
                })
            })?;
        if manifest.schema_version != SCHEMA_VERSION {
            return Err(PackageError::UnsupportedSchema {
                found: manifest.schema_version,
                supported: SCHEMA_VERSION,
            });
        }
        let project = store.load()?;
        let ir = &project.ir;
        verify_paths_and_bounds(ir, &manifest)?;
        verify_coverage(ir, &project, &manifest)?;
        verify_hashes(store, &manifest)?;
        Ok(ProjectPackage { manifest, project })
    }

    /// Atomically persists transcript bytes, updates the manifest SHA-256, returns the refreshed `context_fingerprint`.
    pub fn persist_transcript(
        store: &mut dyn ProjectStore,
        rel_path: &str,
        transcript_bytes: &[u8],
    ) -> Result<Fingerprint, PackageError> {
        persist_context_file(store, rel_path, transcript_bytes, true)
    }

    /// Atomically persists semantic telemetry bytes, updates the manifest SHA-256, returns the refreshed `context_fingerprint`.
    pub fn persist_semantic(
        store: &mut dyn ProjectStore,
        rel_path: &str,
        semantic_bytes: &[u8],
    ) -> Result<Fingerprint, PackageError> {
        persist_context_file(store, rel_path, semantic_bytes, false)
    }
}

fn persist_context_file(
    store: &mut dyn ProjectStore,
    rel_path: &str,
    bytes: &[u8],
    is_transcript: bool,
) -> Result<Fingerprint, PackageError> {
    let _integrity = crate::package_lock::lock_package_integrity();
    check_path(rel_path)?;
    let parse = |path: &str, source| {
        PackageError::Store(StoreError::Parse {
            path: path.into(),
            source,
        })
    };
    let mut manifest: Manifest = serde_json::from_slice(&store.read("manifest.json")?)
        .map_err(|s| parse("manifest.json", s))?;
    if manifest.schema_version != SCHEMA_VERSION {
        return Err(PackageError::UnsupportedSchema {
            found: manifest.schema_version,
            supported: SCHEMA_VERSION,
        });
    }
    let ir: ProjectIr = serde_json::from_slice(&store.read("project.json")?)
        .map_err(|s| parse("project.json", s))?;
    let input_jsonl = store.read(&ir.telemetry.input)?;
    let (semantic_owned, transcript_owned) = if is_transcript {
        (store.read(&ir.telemetry.semantic)?, Some(bytes.to_vec()))
    } else {
        let tr = match store.read(&ir.transcript.rel_path) {
            Ok(b) => Some(b),
            Err(StoreError::NotFound { .. }) => None,
            Err(e) => return Err(e.into()),
        };
        (bytes.to_vec(), tr)
    };
    store.write_atomic(rel_path, bytes)?;
    manifest.files.insert(rel_path.to_owned(), sha256(bytes));
    let manifest_bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|source| PackageError::Store(StoreError::Serialize { source }))?;
    store.write_atomic("manifest.json", &manifest_bytes)?;
    Ok(context_fingerprint(&ContextInputs {
        input_jsonl: &input_jsonl,
        semantic_jsonl: &semantic_owned,
        transcript_json: transcript_owned.as_deref(),
    }))
}

/// Rejects any path that would not resolve identically on Windows and macOS.
fn check_path(path: &str) -> Result<(), PackageError> {
    let unsafe_path = |reason: &'static str| PackageError::UnsafePath {
        path: path.to_owned(),
        reason,
    };
    if path.is_empty() {
        return Err(unsafe_path("empty path"));
    }
    if path.contains('\\') {
        return Err(unsafe_path("backslash separator; use '/'"));
    }
    if path.starts_with('/') {
        return Err(unsafe_path("absolute path"));
    }
    for component in path.split('/') {
        if component.is_empty() {
            return Err(unsafe_path("empty component"));
        }
        match component {
            "." => return Err(unsafe_path("'.' component")),
            ".." => return Err(unsafe_path("'..' escapes the package")),
            ".cache" => {
                return Err(unsafe_path(
                    "'.cache' is disposable and not part of package integrity",
                ));
            }
            _ => {}
        }
        if component.contains(':') {
            return Err(unsafe_path("drive or stream separator ':'"));
        }
    }
    Ok(())
}

fn check_range(
    material: &Material,
    source: [TimeUs; 2],
    segment_id: &str,
) -> Result<(), PackageError> {
    let out = |reason: &'static str| PackageError::TimestampOutOfBounds {
        segment_id: segment_id.to_owned(),
        reason,
    };
    if source[0].0 > source[1].0 {
        return Err(out("source end precedes source start"));
    }
    if source[0].0 < 0 {
        return Err(out("negative source timestamp"));
    }
    if source[1].0 > material.duration_us.0 {
        return Err(out("source end exceeds the material duration"));
    }
    Ok(())
}

fn verify_paths_and_bounds(ir: &ProjectIr, manifest: &Manifest) -> Result<(), PackageError> {
    // Manifest keys are checked first so an unsafe manifest entry is diagnosed as such,
    // not as a missing listing for the file it replaced.
    for path in manifest.files.keys() {
        check_path(path)?;
    }
    for (id, material) in &ir.materials {
        check_path(&material.rel_path)?;
        let out = |reason: &'static str| PackageError::TimestampOutOfBounds {
            segment_id: id.clone(),
            reason,
        };
        if material.duration_us.0 < 0 {
            return Err(out("negative material duration"));
        }
        if material.origin_us.0 < 0 {
            return Err(out("negative material origin"));
        }
    }
    check_path(&ir.telemetry.input)?;
    check_path(&ir.telemetry.semantic)?;
    check_path(&ir.transcript.rel_path)?;

    for segment in ir.tracks.iter().flat_map(|t| t.segments.iter()) {
        let (material_id, source) = match &segment.anchor {
            SegmentAnchor::Media {
                material_id,
                source,
                speed,
            } => {
                if !crate::command::is_valid_speed(*speed) {
                    return Err(PackageError::TimestampOutOfBounds {
                        segment_id: segment.id.clone(),
                        reason: "speed must be a finite number in 0.1..=16.0",
                    });
                }
                (material_id, *source)
            }
            SegmentAnchor::Derived { anchor } => (&anchor.material_id, anchor.source),
        };
        let material =
            ir.materials
                .get(material_id)
                .ok_or_else(|| PackageError::UnknownMaterial {
                    material_id: material_id.clone(),
                    segment_id: segment.id.clone(),
                })?;
        check_range(material, source, &segment.id)?;
        if let crate::payload::Payload::Subtitle { words, .. } = &segment.payload {
            for word in words {
                check_range(material, word.source, &segment.id)?;
            }
        }
    }
    for marker in &ir.markers {
        let material = ir
            .materials
            .get(&marker.anchor.material_id)
            .ok_or_else(|| PackageError::UnknownMaterial {
                material_id: marker.anchor.material_id.clone(),
                segment_id: marker.id.clone(),
            })?;
        check_range(material, marker.anchor.source, &marker.id)?;
    }
    Ok(())
}

/// Every read-only input the IR references must be listed; the transcript may be absent
/// everywhere, but if it exists on disk it must be listed, and vice versa.
fn verify_coverage(
    ir: &ProjectIr,
    project: &StoredProject,
    manifest: &Manifest,
) -> Result<(), PackageError> {
    let mut referenced: Vec<&str> = ir.materials.values().map(|m| m.rel_path.as_str()).collect();
    referenced.push(ir.telemetry.input.as_str());
    referenced.push(ir.telemetry.semantic.as_str());
    for path in referenced {
        if !manifest.files.contains_key(path) {
            return Err(PackageError::UnlistedInput {
                path: path.to_owned(),
            });
        }
    }
    let listed = manifest.files.contains_key(&ir.transcript.rel_path);
    match (listed, project.transcript_json.is_some()) {
        (false, true) => Err(PackageError::UnlistedInput {
            path: ir.transcript.rel_path.clone(),
        }),
        _ => Ok(()),
    }
}

fn verify_hashes(store: &dyn ProjectStore, manifest: &Manifest) -> Result<(), PackageError> {
    for (path, expected) in &manifest.files {
        check_path(path)?;
        let bytes = match store.read(path) {
            Ok(bytes) => bytes,
            Err(StoreError::NotFound { .. }) => {
                return Err(PackageError::MissingFile { path: path.clone() });
            }
            Err(other) => return Err(PackageError::Store(other)),
        };
        let actual = sha256(&bytes);
        if actual != *expected {
            return Err(PackageError::HashMismatch {
                path: path.clone(),
                expected: expected.clone(),
                actual,
            });
        }
    }
    Ok(())
}
