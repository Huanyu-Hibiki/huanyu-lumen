use std::fmt;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::model::ProjectIr;

/// A `sha256:<64 hex>` digest. Used for the two fingerprints a transaction must carry
/// (decision I4): `project_fingerprint` over the canonical IR and `context_fingerprint`
/// over the read-only inputs.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Fingerprint(String);

impl Fingerprint {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// SHA-256 of `bytes`, wrapped as a [`Fingerprint`] (`sha256:<hex>`).
pub fn sha256(bytes: &[u8]) -> Fingerprint {
    Fingerprint(format!("sha256:{:x}", Sha256::digest(bytes)))
}

/// Streaming SHA-256 of a file on disk (64 KiB chunks, safe for multi-GB media).
pub fn sha256_file(path: &std::path::Path) -> std::io::Result<Fingerprint> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0_u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(Fingerprint(format!("sha256:{:x}", hasher.finalize())))
}

impl ProjectIr {
    /// SHA-256 over the canonical serialization of this IR (`BTreeMap` key order and
    /// fixed struct field order make the bytes independent of file formatting).
    pub fn project_fingerprint(&self) -> Fingerprint {
        let bytes = serde_json::to_vec(self).expect("ProjectIr serialization cannot fail");
        sha256(&bytes)
    }
}

/// Read-only inputs a proposal depends on, as raw file bytes from the project package.
pub struct ContextInputs<'a> {
    pub input_jsonl: &'a [u8],
    pub semantic_jsonl: &'a [u8],
    /// Absent until the first local ASR run has produced `transcript/raw.json`.
    pub transcript_json: Option<&'a [u8]>,
}

/// Domain separator for the context fingerprint framing; bump on any framing change.
const CONTEXT_DOMAIN: &[u8] = b"lumen/context/1";

/// SHA-256 over the telemetry and transcript inputs. Framing per part:
/// `0x01 || name_len(u16 BE) || name || data_len(u64 BE) || data`, or
/// `0x00 || name_len(u16 BE) || name` when the part is absent, so no two different
/// input sets can ever produce the same byte stream.
pub fn context_fingerprint(inputs: &ContextInputs<'_>) -> Fingerprint {
    let mut framed = Vec::new();
    framed.extend_from_slice(CONTEXT_DOMAIN);
    push_part(&mut framed, "input", Some(inputs.input_jsonl));
    push_part(&mut framed, "semantic", Some(inputs.semantic_jsonl));
    push_part(&mut framed, "transcript", inputs.transcript_json);
    sha256(&framed)
}

fn push_part(out: &mut Vec<u8>, name: &str, data: Option<&[u8]>) {
    let name = name.as_bytes();
    let present = data.is_some();
    out.push(u8::from(present));
    out.extend_from_slice(&(name.len() as u16).to_be_bytes());
    out.extend_from_slice(name);
    if let Some(data) = data {
        out.extend_from_slice(&(data.len() as u64).to_be_bytes());
        out.extend_from_slice(data);
    }
}
