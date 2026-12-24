//! Zero-dependency HTTP transport seam (`curl` / `curl.exe`) for
//! optional Cloud ASR engines (ADR-0004, amended 2026-12-24).

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub use crate::cloud_util::{base64_encode, normalize_cloud_segments, pseudo_request_id};
use crate::error::AsrError;
use crate::models::CancelToken;

const CURL_MAX_TIME_SECS: u64 = 180;

/// Raw HTTP response returned by a [`CloudHttpTransport`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub body: Vec<u8>,
}

/// One text field in a multipart/form-data request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultipartField {
    pub name: String,
    pub value: String,
}

/// Pluggable HTTP seam so Cloud ASR adapters are fully testable offline.
pub trait CloudHttpTransport: Send + Sync {
    fn get(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        cancel: &CancelToken,
    ) -> Result<HttpResponse, AsrError>;

    fn post_json(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        body: &[u8],
        cancel: &CancelToken,
    ) -> Result<HttpResponse, AsrError>;

    fn post_multipart(
        &self,
        url: &str,
        fields: &[MultipartField],
        file_field: &str,
        file_name: &str,
        file_bytes: &[u8],
        cancel: &CancelToken,
    ) -> Result<HttpResponse, AsrError>;
}

/// OS `curl` / `curl.exe` transport writing secrets and payloads into `0600`
/// temporary files (never passing API keys in command-line arguments).
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemCurlTransport;

struct TempFileGuard {
    paths: Vec<PathBuf>,
}

impl TempFileGuard {
    fn new() -> Self {
        Self { paths: Vec::new() }
    }

    fn alloc(&mut self, prefix: &str, bytes: &[u8]) -> Result<PathBuf, AsrError> {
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
        write_private_file(&path, bytes)?;
        self.paths.push(path.clone());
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

fn write_private_file(path: &Path, bytes: &[u8]) -> Result<(), AsrError> {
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
    #[cfg(not(unix))]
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

/// Validates and serializes HTTP headers into curl `-K` config syntax.
pub fn build_curl_header_config(headers: &[(&str, &str)]) -> Result<String, AsrError> {
    let mut cfg = String::new();
    for (k, v) in headers {
        if k.is_empty()
            || k.contains(['\r', '\n', '"', '\\', ':'])
            || v.contains(['\r', '\n', '"', '\\'])
        {
            return Err(AsrError::Cloud {
                provider: "http",
                detail: format!("unsafe HTTP header `{k}` rejected"),
            });
        }
        cfg.push_str(&format!("header = \"{k}: {v}\"\n"));
    }
    Ok(cfg)
}

fn curl_binary() -> &'static str {
    if cfg!(windows) { "curl.exe" } else { "curl" }
}

fn parse_status_and_body(raw: Vec<u8>) -> Result<HttpResponse, AsrError> {
    let Some(pos) = raw.iter().rposition(|&b| b == b'\n') else {
        return Err(AsrError::Cloud {
            provider: "http",
            detail: "missing HTTP status trailer from curl".into(),
        });
    };
    let code_str = std::str::from_utf8(&raw[pos + 1..]).unwrap_or("").trim();
    let status = code_str.parse::<u16>().map_err(|_| AsrError::Cloud {
        provider: "http",
        detail: format!("invalid HTTP status `{code_str}` from curl"),
    })?;
    let mut body = raw;
    body.truncate(pos);
    Ok(HttpResponse { status, body })
}

fn run_curl_with_cancel(cmd: &mut Command, cancel: &CancelToken) -> Result<HttpResponse, AsrError> {
    if cancel.is_cancelled() {
        return Err(AsrError::Cancelled);
    }
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| AsrError::Cloud {
            provider: "http",
            detail: format!("failed to spawn {}: {e}", curl_binary()),
        })?;
    let started = Instant::now();
    loop {
        if cancel.is_cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(AsrError::Cancelled);
        }
        if started.elapsed() > Duration::from_secs(CURL_MAX_TIME_SECS + 15) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(AsrError::Cloud {
                provider: "http",
                detail: "HTTP request timed out".into(),
            });
        }
        match child.try_wait()? {
            Some(_) => break,
            None => std::thread::sleep(Duration::from_millis(50)),
        }
    }
    let output = child.wait_with_output()?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(AsrError::Cloud {
            provider: "http",
            detail: format!("curl failed ({:?}): {stderr}", output.status.code()),
        });
    }
    parse_status_and_body(output.stdout)
}

impl CloudHttpTransport for SystemCurlTransport {
    fn get(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        cancel: &CancelToken,
    ) -> Result<HttpResponse, AsrError> {
        let mut guards = TempFileGuard::new();
        let mut cmd = Command::new(curl_binary());
        cmd.args([
            "-sS",
            "--max-time",
            &CURL_MAX_TIME_SECS.to_string(),
            "-w",
            "\n%{http_code}",
        ]);
        if !headers.is_empty() {
            let cfg = build_curl_header_config(headers)?;
            let cfg_path = guards.alloc("hdr", cfg.as_bytes())?;
            cmd.arg("-K").arg(&cfg_path);
        }
        cmd.arg(url);
        run_curl_with_cancel(&mut cmd, cancel)
    }

    fn post_json(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        body: &[u8],
        cancel: &CancelToken,
    ) -> Result<HttpResponse, AsrError> {
        let mut guards = TempFileGuard::new();
        let cfg = build_curl_header_config(headers)?;
        let cfg_path = guards.alloc("hdr", cfg.as_bytes())?;
        let body_path = guards.alloc("body", body)?;
        let mut cmd = Command::new(curl_binary());
        cmd.args([
            "-sS",
            "-X",
            "POST",
            "--max-time",
            &CURL_MAX_TIME_SECS.to_string(),
            "-K",
        ])
        .arg(&cfg_path)
        .arg("--data-binary")
        .arg(format!("@{}", body_path.display()))
        .args(["-w", "\n%{http_code}"])
        .arg(url);
        run_curl_with_cancel(&mut cmd, cancel)
    }

    fn post_multipart(
        &self,
        url: &str,
        fields: &[MultipartField],
        file_field: &str,
        file_name: &str,
        file_bytes: &[u8],
        cancel: &CancelToken,
    ) -> Result<HttpResponse, AsrError> {
        let mut guards = TempFileGuard::new();
        let audio_path = guards.alloc("audio", file_bytes)?;
        let mut cmd = Command::new(curl_binary());
        cmd.args([
            "-sS",
            "-X",
            "POST",
            "--max-time",
            &CURL_MAX_TIME_SECS.to_string(),
        ]);
        for field in fields {
            cmd.arg("-F").arg(format!("{}={}", field.name, field.value));
        }
        cmd.arg("-F")
            .arg(format!(
                "{file_field}=@{};filename={file_name}",
                audio_path.display()
            ))
            .args(["-w", "\n%{http_code}"])
            .arg(url);
        run_curl_with_cancel(&mut cmd, cancel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_curl_config_header_injection() {
        assert!(build_curl_header_config(&[("Authorization", "Bearer ok")]).is_ok());
        assert!(build_curl_header_config(&[("X-Key", "bad\nurl = evil")]).is_err());
        assert!(build_curl_header_config(&[("X-Key", "bad\"quote")]).is_err());
    }
}
