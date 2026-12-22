use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use crate::fingerprint::{ContextInputs, Fingerprint, context_fingerprint};
use crate::model::ProjectIr;

/// Failure of a [`ProjectStore`] operation. Always names the offending relative path.
#[derive(Debug)]
pub enum StoreError {
    NotFound {
        path: String,
    },
    Io {
        path: String,
        source: io::Error,
    },
    Parse {
        path: String,
        source: serde_json::Error,
    },
    Serialize {
        source: serde_json::Error,
    },
    /// A versioned auxiliary file (e.g. the pending proposal) was written by a
    /// newer schema than this build understands.
    UnsupportedVersion {
        path: String,
        found: u32,
        expected: u32,
    },
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::NotFound { path } => write!(f, "{path}: not found"),
            StoreError::Io { path, source } => write!(f, "{path}: {source}"),
            StoreError::Parse { path, source } => write!(f, "{path}: invalid JSON: {source}"),
            StoreError::Serialize { source } => {
                write!(f, "project IR cannot be serialized: {source}")
            }
            StoreError::UnsupportedVersion {
                path,
                found,
                expected,
            } => {
                write!(
                    f,
                    "{path}: schema version {found} is not supported (expected {expected})"
                )
            }
        }
    }
}

impl std::error::Error for StoreError {}

/// A project loaded from a store: the IR plus the raw read-only inputs.
pub struct StoredProject {
    pub ir: ProjectIr,
    pub input_jsonl: Vec<u8>,
    pub semantic_jsonl: Vec<u8>,
    pub transcript_json: Option<Vec<u8>>,
}

impl std::fmt::Debug for StoredProject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredProject")
            .field("ir", &self.ir)
            .field(
                "input_jsonl",
                &format_args!("{} bytes", self.input_jsonl.len()),
            )
            .field(
                "semantic_jsonl",
                &format_args!("{} bytes", self.semantic_jsonl.len()),
            )
            .field(
                "transcript_json",
                &self
                    .transcript_json
                    .as_ref()
                    .map_or("none".to_owned(), |b| format!("{} bytes", b.len())),
            )
            .finish()
    }
}

impl StoredProject {
    pub fn context_inputs(&self) -> ContextInputs<'_> {
        ContextInputs {
            input_jsonl: &self.input_jsonl,
            semantic_jsonl: &self.semantic_jsonl,
            transcript_json: self.transcript_json.as_deref(),
        }
    }

    pub fn context_fingerprint(&self) -> Fingerprint {
        context_fingerprint(&self.context_inputs())
    }
}

/// Storage seam for `.lumenproj` (architecture §3): adapters implement two I/O
/// primitives; all project logic lives in the default methods so the in-memory and
/// on-disk adapters can never drift apart.
pub trait ProjectStore {
    fn read(&self, rel_path: &str) -> Result<Vec<u8>, StoreError>;
    /// Writes `bytes` so that readers see either the previous content or the new one.
    fn write_atomic(&mut self, rel_path: &str, bytes: &[u8]) -> Result<(), StoreError>;
    /// Deletes a file. A missing file is a successful no-op so every cleanup
    /// path is idempotent.
    fn delete(&mut self, rel_path: &str) -> Result<(), StoreError>;

    /// Reads the pending proposal staged inside the package (M2-4: the handoff
    /// between a headless `lumen` CLI submit and the App review bar). Absent
    /// file means "nothing pending".
    fn read_pending_proposal(
        &self,
    ) -> Result<Option<crate::proposal::PendingProposal>, StoreError> {
        let bytes = match self.read(crate::proposal::PENDING_PROPOSAL_PATH) {
            Ok(bytes) => bytes,
            Err(StoreError::NotFound { .. }) => return Ok(None),
            Err(other) => return Err(other),
        };
        let proposal: crate::proposal::PendingProposal =
            serde_json::from_slice(&bytes).map_err(|source| StoreError::Parse {
                path: crate::proposal::PENDING_PROPOSAL_PATH.into(),
                source,
            })?;
        if proposal.schema_version != crate::proposal::PENDING_PROPOSAL_SCHEMA_VERSION {
            return Err(StoreError::UnsupportedVersion {
                path: crate::proposal::PENDING_PROPOSAL_PATH.into(),
                found: proposal.schema_version,
                expected: crate::proposal::PENDING_PROPOSAL_SCHEMA_VERSION,
            });
        }
        Ok(Some(proposal))
    }

    /// Stages the pending proposal as one atomic replace.
    fn write_pending_proposal(
        &mut self,
        proposal: &crate::proposal::PendingProposal,
    ) -> Result<(), StoreError> {
        let bytes = serde_json::to_vec_pretty(proposal)
            .map_err(|source| StoreError::Serialize { source })?;
        self.write_atomic(crate::proposal::PENDING_PROPOSAL_PATH, &bytes)
    }

    /// Clears the pending proposal after the App accepted or rejected it.
    fn delete_pending_proposal(&mut self) -> Result<(), StoreError> {
        self.delete(crate::proposal::PENDING_PROPOSAL_PATH)
    }

    /// Reads `project.json`, then the telemetry and transcript files it names.
    /// The transcript is optional (absent until the first ASR run); telemetry is not.
    fn load(&self) -> Result<StoredProject, StoreError> {
        let bytes = self.read("project.json")?;
        let ir: ProjectIr = serde_json::from_slice(&bytes).map_err(|source| StoreError::Parse {
            path: "project.json".into(),
            source,
        })?;
        let input_jsonl = self.read(&ir.telemetry.input)?;
        let semantic_jsonl = self.read(&ir.telemetry.semantic)?;
        let transcript_json = match self.read(&ir.transcript.rel_path) {
            Ok(bytes) => Some(bytes),
            Err(StoreError::NotFound { .. }) => None,
            Err(other) => return Err(other),
        };
        Ok(StoredProject {
            ir,
            input_jsonl,
            semantic_jsonl,
            transcript_json,
        })
    }

    /// Persists the IR as human-readable JSON in one atomic replace.
    fn save(&mut self, ir: &ProjectIr) -> Result<(), StoreError> {
        let bytes =
            serde_json::to_vec_pretty(ir).map_err(|source| StoreError::Serialize { source })?;
        self.write_atomic("project.json", &bytes)
    }
}

/// In-memory adapter: drives unit and UI tests; `write_atomic` is trivially atomic.
#[derive(Debug, Default, Clone)]
pub struct MemProjectStore {
    files: BTreeMap<String, Vec<u8>>,
}

impl MemProjectStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, rel_path: &str, bytes: impl Into<Vec<u8>>) -> &mut Self {
        self.files.insert(rel_path.into(), bytes.into());
        self
    }

    /// Removes a file; lets tests inject "file missing on disk" faults.
    pub fn remove(&mut self, rel_path: &str) -> Option<Vec<u8>> {
        self.files.remove(rel_path)
    }
}

impl ProjectStore for MemProjectStore {
    fn read(&self, rel_path: &str) -> Result<Vec<u8>, StoreError> {
        self.files
            .get(rel_path)
            .cloned()
            .ok_or_else(|| StoreError::NotFound {
                path: rel_path.into(),
            })
    }

    fn write_atomic(&mut self, rel_path: &str, bytes: &[u8]) -> Result<(), StoreError> {
        self.files.insert(rel_path.into(), bytes.to_vec());
        Ok(())
    }

    fn delete(&mut self, rel_path: &str) -> Result<(), StoreError> {
        self.files.remove(rel_path);
        Ok(())
    }
}

/// On-disk adapter over a `.lumenproj` directory.
#[derive(Debug)]
pub struct DirProjectStore {
    root: PathBuf,
}

impl DirProjectStore {
    pub fn open(root: impl Into<PathBuf>) -> Self {
        DirProjectStore { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}

impl ProjectStore for DirProjectStore {
    fn read(&self, rel_path: &str) -> Result<Vec<u8>, StoreError> {
        std::fs::read(self.root.join(rel_path)).map_err(|source| match source.kind() {
            io::ErrorKind::NotFound => StoreError::NotFound {
                path: rel_path.into(),
            },
            _ => StoreError::Io {
                path: rel_path.into(),
                source,
            },
        })
    }

    fn write_atomic(&mut self, rel_path: &str, bytes: &[u8]) -> Result<(), StoreError> {
        let target = self.root.join(rel_path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|source| StoreError::Io {
                path: rel_path.into(),
                source,
            })?;
        }
        // Unique sibling temp file (full filename + pid + monotonic counter)
        // prevents collisions across foo.json/foo.txt or concurrent saves.
        static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let name = target.file_name().and_then(|n| n.to_str()).unwrap_or("tmp");
        let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tmp = target.with_file_name(format!("{name}.tmp-{}-{seq}", std::process::id()));
        std::fs::write(&tmp, bytes).map_err(|source| StoreError::Io {
            path: rel_path.into(),
            source,
        })?;
        if let Err(source) = std::fs::rename(&tmp, &target) {
            let _ = std::fs::remove_file(&tmp);
            return Err(StoreError::Io {
                path: rel_path.into(),
                source,
            });
        }
        Ok(())
    }

    fn delete(&mut self, rel_path: &str) -> Result<(), StoreError> {
        match std::fs::remove_file(self.root.join(rel_path)) {
            Ok(()) => Ok(()),
            Err(source) if source.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(source) => Err(StoreError::Io {
                path: rel_path.into(),
                source,
            }),
        }
    }
}
