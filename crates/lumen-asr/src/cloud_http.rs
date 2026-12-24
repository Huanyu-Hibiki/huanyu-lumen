//! Zero-dependency HTTP transport seam (`curl` / `curl.exe`) for
//! optional Cloud ASR engines (ADR-0004, amended 2026-12-24).

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[cfg(test)]
use crate::cloud_url::cloud_error;
use crate::cloud_url::{CURL_MAX_TIME_SECS, push_url};
pub use crate::cloud_url::{request_timeout_secs, validate_aliyun_base_url, validate_cloud_url};
pub use crate::cloud_util::{base64_encode, normalize_cloud_segments, pseudo_request_id};
use crate::error::AsrError;
use crate::models::CancelToken;
use crate::private_file::TempFileGuard;

/// Raw HTTP response returned by a [`CloudHttpTransport`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub body: Vec<u8>,
}

/// One text field in a multipart/form-data request (may carry credentials:
/// `Debug` never prints the value).
#[derive(Clone, PartialEq, Eq)]
pub struct MultipartField {
    pub name: String,
    pub value: String,
}

impl std::fmt::Debug for MultipartField {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MultipartField")
            .field("name", &self.name)
            .field("value", &crate::cloud_config::redacted(&self.value))
            .finish()
    }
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

/// Serializes multipart text fields into curl `-K` config syntax
/// (`form-string`), so credentials such as OSS `Signature` / `policy` never
/// appear in the process argument list. Values are taken literally by curl.
pub fn build_curl_form_config(fields: &[MultipartField]) -> Result<String, AsrError> {
    let reject = |what: &str, value: &str| AsrError::Cloud {
        provider: "http",
        detail: format!("unsafe multipart {what} `{value}` rejected"),
    };
    let mut cfg = String::new();
    for field in fields {
        if field.name.is_empty() || field.name.contains(['=', '\r', '\n', '\0', '"', '\\']) {
            return Err(reject("field name", &field.name));
        }
        if field.value.contains(['\r', '\n', '\0', '"', '\\']) {
            return Err(reject("field value", &field.name));
        }
        cfg.push_str(&format!(
            "form-string = \"{}={}\"\n",
            field.name, field.value
        ));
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

fn run_curl_with_cancel(
    cmd: &mut Command,
    cancel: &CancelToken,
    timeout: Duration,
) -> Result<HttpResponse, AsrError> {
    if cancel.is_cancelled() {
        return Err(AsrError::Cancelled);
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| AsrError::Cloud {
            provider: "http",
            detail: format!("failed to spawn {}: {e}", curl_binary()),
        })?;
    // Drain both pipes on dedicated threads: a body larger than the OS pipe
    // buffer would otherwise block curl forever while we only `try_wait`.
    let stdout_reader = child.stdout.take().map(spawn_pipe_reader);
    let stderr_reader = child.stderr.take().map(spawn_pipe_reader);
    let started = Instant::now();
    let status = loop {
        if cancel.is_cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(AsrError::Cancelled);
        }
        if started.elapsed() > timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Err(AsrError::Cloud {
                provider: "http",
                detail: "HTTP request timed out".into(),
            });
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e.into());
            }
        }
    };
    let stdout = join_reader(stdout_reader);
    let stderr = join_reader(stderr_reader);
    if !status.success() {
        let stderr = String::from_utf8_lossy(&stderr).trim().to_owned();
        return Err(AsrError::Cloud {
            provider: "http",
            detail: format!("curl failed ({:?}): {stderr}", status.code()),
        });
    }
    parse_status_and_body(stdout)
}

fn spawn_pipe_reader<R: std::io::Read + Send + 'static>(
    mut pipe: R,
) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = pipe.read_to_end(&mut buf);
        buf
    })
}

fn join_reader(reader: Option<std::thread::JoinHandle<Vec<u8>>>) -> Vec<u8> {
    reader.and_then(|h| h.join().ok()).unwrap_or_default()
}

fn base_command(timeout_secs: u64) -> Command {
    let mut cmd = Command::new(curl_binary());
    cmd.args([
        "-sS",
        "--max-time",
        &timeout_secs.to_string(),
        "-w",
        "\n%{http_code}",
    ]);
    cmd
}

/// Builds the `curl` invocation for `GET` without spawning it.
fn get_command(
    guards: &mut TempFileGuard,
    url: &str,
    headers: &[(&str, &str)],
) -> Result<Command, AsrError> {
    let mut cfg = build_curl_header_config(headers)?;
    push_url(&mut cfg, url)?;
    let cfg_path = guards.alloc("hdr", cfg.as_bytes())?;
    let mut cmd = base_command(CURL_MAX_TIME_SECS);
    cmd.arg("-K").arg(&cfg_path);
    Ok(cmd)
}

/// Builds the `curl` invocation for `POST` with a JSON body without spawning it.
fn post_json_command(
    guards: &mut TempFileGuard,
    url: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> Result<(Command, u64), AsrError> {
    let mut cfg = build_curl_header_config(headers)?;
    push_url(&mut cfg, url)?;
    let cfg_path = guards.alloc("hdr", cfg.as_bytes())?;
    let body_path = guards.alloc("body", body)?;
    let timeout_secs = request_timeout_secs(body.len());
    let mut cmd = base_command(timeout_secs);
    cmd.args(["-X", "POST", "-K"])
        .arg(&cfg_path)
        .arg("--data-binary")
        .arg(format!("@{}", body_path.display()));
    Ok((cmd, timeout_secs))
}

/// Builds the `curl` invocation for a multipart upload without spawning it.
/// Every text field and the URL travel through the `0600` config file; only
/// the audio file path (not a secret) stays on the command line.
fn post_multipart_command(
    guards: &mut TempFileGuard,
    url: &str,
    fields: &[MultipartField],
    file_field: &str,
    file_name: &str,
    file_bytes: &[u8],
) -> Result<(Command, u64), AsrError> {
    let audio_path = guards.alloc("audio", file_bytes)?;
    let mut cfg = build_curl_form_config(fields)?;
    push_url(&mut cfg, url)?;
    let cfg_path = guards.alloc("form", cfg.as_bytes())?;
    let timeout_secs = request_timeout_secs(file_bytes.len());
    let mut cmd = base_command(timeout_secs);
    cmd.args(["-X", "POST", "-K"])
        .arg(&cfg_path)
        .arg("-F")
        .arg(format!(
            "{file_field}=@{};filename={file_name}",
            audio_path.display()
        ));
    Ok((cmd, timeout_secs))
}

impl CloudHttpTransport for SystemCurlTransport {
    fn get(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        cancel: &CancelToken,
    ) -> Result<HttpResponse, AsrError> {
        let mut guards = TempFileGuard::new();
        let mut cmd = get_command(&mut guards, url, headers)?;
        run_curl_with_cancel(&mut cmd, cancel, transport_timeout(CURL_MAX_TIME_SECS))
    }

    fn post_json(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        body: &[u8],
        cancel: &CancelToken,
    ) -> Result<HttpResponse, AsrError> {
        let mut guards = TempFileGuard::new();
        let (mut cmd, timeout_secs) = post_json_command(&mut guards, url, headers, body)?;
        run_curl_with_cancel(&mut cmd, cancel, transport_timeout(timeout_secs))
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
        let (mut cmd, timeout_secs) =
            post_multipart_command(&mut guards, url, fields, file_field, file_name, file_bytes)?;
        run_curl_with_cancel(&mut cmd, cancel, transport_timeout(timeout_secs))
    }
}

/// Parent-side deadline: curl enforces `--max-time` itself; we only add slack.
fn transport_timeout(curl_max_time_secs: u64) -> Duration {
    Duration::from_secs(curl_max_time_secs + 15)
}

#[cfg(test)]
#[path = "cloud_http_tests.rs"]
mod tests;
