//! `0600` temporary files for the curl transport: secrets, request bodies and
//! `-K` configs never touch the argument list and are removed on every path.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::error::AsrError;

pub(crate) struct TempFileGuard {
    paths: Vec<PathBuf>,
}

impl TempFileGuard {
    pub(crate) fn new() -> Self {
        Self { paths: Vec::new() }
    }

    pub(crate) fn alloc(&mut self, prefix: &str, bytes: &[u8]) -> Result<PathBuf, AsrError> {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let ns = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lumen-asr-{prefix}-{}-{ns}-{id}",
            std::process::id()
        ));
        // Register before writing so a failed `write_all`/`flush` still gets cleaned up by `Drop`.
        self.paths.push(path.clone());
        write_private_file(&path, bytes)?;
        Ok(path)
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        for p in &self.paths {
            let _ = fs::remove_file(p);
        }
    }
}

pub(crate) fn write_private_file(path: &Path, bytes: &[u8]) -> Result<(), AsrError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?;
        f.write_all(bytes)?;
        f.flush()?;
    }
    #[cfg(windows)]
    {
        let mut f = crate::windows_dacl::create_private_file(path)?;
        f.write_all(bytes)?;
        f.flush()?;
    }
    #[cfg(not(any(unix, windows)))]
    {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?;
        f.write_all(bytes)?;
        f.flush()?;
    }
    Ok(())
}
