//! Streaming file SHA-256 helper hosted in `lumen-capture` so `lumen-ir`
//! keeps `fingerprint.rs` pure (zero `std::fs` I/O).

use std::io::Read;
use std::path::Path;

use lumen_ir::{Fingerprint, sha256};
use sha2::{Digest, Sha256};

/// Computes `sha256:<hex>` of a file on disk using a fixed 64 KiB buffer.
pub(crate) fn sha256_file(path: &Path) -> std::io::Result<Fingerprint> {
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
    let hex = format!("{:x}", hasher.finalize());
    // Reuse `lumen_ir::Fingerprint` constructor contract via serde transparency.
    let fp: Fingerprint =
        serde_json::from_value(serde_json::Value::String(format!("sha256:{hex}")))
            .expect("sha256 fingerprint string always deserializes");
    let _ = sha256;
    Ok(fp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streaming_sha256_matches_in_memory_hash_past_buffer_size() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("blob.bin");
        let data: Vec<u8> = (0..(130 * 1024)).map(|i| (i % 251) as u8).collect();
        std::fs::write(&path, &data).unwrap();
        assert_eq!(sha256_file(&path).unwrap(), sha256(&data));
    }
}
