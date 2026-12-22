use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::error::AsrError;

const IO_BUF_BYTES: usize = 64 * 1024;
static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Metadata for a pinned local Whisper model (verified from Hugging Face Git LFS pointers).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelSpec {
    pub id: &'static str,
    pub filename: &'static str,
    pub sha256: &'static str,
    pub size_bytes: u64,
    pub download_url: &'static str,
    pub is_default: bool,
}

/// Built-in Whisper model catalog (ADR-0004: default `small`, optional `large-v3-turbo`).
pub const BUILTIN_MODELS: &[ModelSpec] = &[
    ModelSpec {
        id: "ggml-small",
        filename: "ggml-small.bin",
        sha256: "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b",
        size_bytes: 487_601_967,
        download_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.bin",
        is_default: true,
    },
    ModelSpec {
        id: "ggml-large-v3-turbo",
        filename: "ggml-large-v3-turbo.bin",
        sha256: "1fc70f774d38eb169993ac391eea357ef47c88757ef72ee5943879b7e8e2bc69",
        size_bytes: 1_624_555_275,
        download_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo.bin",
        is_default: false,
    },
];

/// Installation state reported for a catalog model.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ModelStatus {
    pub id: String,
    pub filename: String,
    pub size_bytes: u64,
    pub is_default: bool,
    pub installed: bool,
    pub path: Option<PathBuf>,
}

/// Cooperative cancellation handle shared across downloads, CLI runs, and worker jobs.
#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self(Arc::new(AtomicBool::new(false)))
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// Progress snapshot emitted while downloading a model file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct DownloadProgress {
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
}

/// Pluggable transport for on-demand model downloads (real curl or offline fake in tests).
pub trait ModelDownloader: Send + Sync {
    fn download_to(
        &self,
        url: &str,
        dest_tmp: &Path,
        total_hint: Option<u64>,
        cancel: &CancelToken,
        on_progress: &mut dyn FnMut(DownloadProgress),
    ) -> Result<(), AsrError>;
}

/// Downloads models using the OS `curl` binary (no TLS revocation bypass flags).
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemCurlDownloader;

impl ModelDownloader for SystemCurlDownloader {
    fn download_to(
        &self,
        url: &str,
        dest_tmp: &Path,
        total_hint: Option<u64>,
        cancel: &CancelToken,
        on_progress: &mut dyn FnMut(DownloadProgress),
    ) -> Result<(), AsrError> {
        let bin = if cfg!(windows) { "curl.exe" } else { "curl" };
        let mut child = Command::new(bin)
            .args(["-fSL", "-o"])
            .arg(dest_tmp)
            .arg(url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;

        loop {
            if cancel.is_cancelled() {
                let _ = child.kill();
                let _ = child.wait();
                return Err(AsrError::Cancelled);
            }
            if let Ok(meta) = fs::metadata(dest_tmp) {
                on_progress(DownloadProgress {
                    downloaded_bytes: meta.len(),
                    total_bytes: total_hint,
                });
            }
            match child.try_wait()? {
                Some(status) if status.success() => return Ok(()),
                Some(status) => {
                    return Err(AsrError::ProcessFailed {
                        code: status.code(),
                        stderr: format!("{bin} download failed for {url}"),
                    });
                }
                None => std::thread::sleep(Duration::from_millis(50)),
            }
        }
    }
}

struct TempFileGuard(PathBuf, bool);

impl TempFileGuard {
    fn path(&self) -> &Path {
        &self.0
    }

    fn commit(&mut self) {
        self.1 = false;
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if self.1 {
            let _ = fs::remove_file(&self.0);
        }
    }
}

/// Manages local Whisper models with pinned SHA-256 verification and atomic installation.
#[derive(Debug, Clone)]
pub struct ModelStore {
    dir: PathBuf,
    catalog: Vec<ModelSpec>,
}

impl ModelStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self::with_catalog(dir, BUILTIN_MODELS.to_vec())
    }

    pub fn with_catalog(dir: impl Into<PathBuf>, catalog: Vec<ModelSpec>) -> Self {
        Self {
            dir: dir.into(),
            catalog,
        }
    }

    pub fn default_models_dir() -> PathBuf {
        if let Ok(override_dir) = std::env::var("LUMEN_MODELS_DIR")
            && !override_dir.is_empty()
        {
            return PathBuf::from(override_dir);
        }
        if cfg!(windows) {
            if let Ok(base) = std::env::var("LOCALAPPDATA") {
                return PathBuf::from(base).join("huanyu-lumen").join("models");
            }
        } else if cfg!(target_os = "macos")
            && let Ok(home) = std::env::var("HOME")
        {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("huanyu-lumen")
                .join("models");
        } else if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("huanyu-lumen")
                .join("models");
        }
        PathBuf::from("models")
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn spec(&self, model_id: &str) -> Result<&ModelSpec, AsrError> {
        self.catalog
            .iter()
            .find(|s| s.id == model_id)
            .ok_or_else(|| AsrError::UnknownModel(model_id.to_owned()))
    }

    fn temp_path(&self, filename: &str) -> PathBuf {
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        self.dir
            .join(format!("{filename}.tmp-{}-{seq}", std::process::id()))
    }

    fn install_verified(
        &self,
        spec: &ModelSpec,
        tmp: &mut TempFileGuard,
    ) -> Result<PathBuf, AsrError> {
        let (actual_hash, actual_size) = hash_and_size(tmp.path())?;
        verify_digest_and_size(spec, &actual_hash, actual_size)?;
        let dest = self.dir.join(spec.filename);
        #[cfg(windows)]
        if dest.exists() {
            fs::remove_file(&dest)?;
        }
        fs::rename(tmp.path(), &dest)?;
        tmp.commit();
        Ok(dest)
    }

    pub fn list_statuses(&self) -> Vec<ModelStatus> {
        self.catalog
            .iter()
            .map(|spec| {
                let path = self.dir.join(spec.filename);
                let installed = path.is_file();
                ModelStatus {
                    id: spec.id.to_owned(),
                    filename: spec.filename.to_owned(),
                    size_bytes: spec.size_bytes,
                    is_default: spec.is_default,
                    installed,
                    path: installed.then_some(path),
                }
            })
            .collect()
    }

    pub fn resolve_verified(&self, model_id: &str) -> Result<PathBuf, AsrError> {
        let spec = self.spec(model_id)?;
        let path = self.dir.join(spec.filename);
        if !path.is_file() {
            return Err(AsrError::ModelNotFound(model_id.to_owned()));
        }
        let (actual_hash, actual_size) = hash_and_size(&path)?;
        verify_digest_and_size(spec, &actual_hash, actual_size)?;
        Ok(path)
    }

    pub fn import_offline(&self, model_id: &str, source: &Path) -> Result<PathBuf, AsrError> {
        let spec = self.spec(model_id)?;
        fs::create_dir_all(&self.dir)?;
        let mut tmp = TempFileGuard(self.temp_path(spec.filename), true);
        let (actual_hash, actual_size) = copy_and_hash(source, tmp.path())?;
        verify_digest_and_size(spec, &actual_hash, actual_size)?;
        let dest = self.dir.join(spec.filename);
        #[cfg(windows)]
        if dest.exists() {
            fs::remove_file(&dest)?;
        }
        fs::rename(tmp.path(), &dest)?;
        tmp.commit();
        Ok(dest)
    }

    pub fn download(
        &self,
        model_id: &str,
        downloader: &dyn ModelDownloader,
        cancel: &CancelToken,
        on_progress: &mut dyn FnMut(DownloadProgress),
    ) -> Result<PathBuf, AsrError> {
        let spec = self.spec(model_id)?;
        fs::create_dir_all(&self.dir)?;
        let mut tmp = TempFileGuard(self.temp_path(spec.filename), true);
        downloader.download_to(
            spec.download_url,
            tmp.path(),
            Some(spec.size_bytes),
            cancel,
            on_progress,
        )?;
        self.install_verified(spec, &mut tmp)
    }

    pub fn remove(&self, model_id: &str) -> Result<(), AsrError> {
        let spec = self.spec(model_id)?;
        let path = self.dir.join(spec.filename);
        if path.exists() {
            fs::remove_file(path)?;
        }
        Ok(())
    }
}

/// Computes the lowercase hex SHA-256 digest of a file in streaming 64 KB chunks.
pub fn sha256_file(path: &Path) -> Result<String, AsrError> {
    Ok(hash_and_size(path)?.0)
}

fn hash_and_size(path: &Path) -> Result<(String, u64), AsrError> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0_u8; IO_BUF_BYTES];
    let mut total = 0_u64;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    Ok((format!("{:x}", hasher.finalize()), total))
}

fn copy_and_hash(source: &Path, dest: &Path) -> Result<(String, u64), AsrError> {
    let mut reader = File::open(source)?;
    let mut writer = File::create(dest)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0_u8; IO_BUF_BYTES];
    let mut total = 0_u64;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        writer.write_all(&buf[..n])?;
        total += n as u64;
    }
    writer.flush()?;
    Ok((format!("{:x}", hasher.finalize()), total))
}

fn verify_digest_and_size(
    spec: &ModelSpec,
    actual_hash: &str,
    actual_size: u64,
) -> Result<(), AsrError> {
    if !actual_hash.eq_ignore_ascii_case(spec.sha256) {
        return Err(AsrError::Sha256Mismatch {
            model_id: spec.id.to_owned(),
            expected: spec.sha256.to_owned(),
            actual: actual_hash.to_owned(),
        });
    }
    if actual_size != spec.size_bytes {
        return Err(AsrError::SizeMismatch {
            model_id: spec.id.to_owned(),
            expected: spec.size_bytes,
            actual: actual_size,
        });
    }
    Ok(())
}
