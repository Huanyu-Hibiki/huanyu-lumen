//! URL validation, error redaction, and timeout sizing for `cloud_http`
//! (split from `cloud_http.rs` so every source file stays <= 400 lines).

use crate::error::AsrError;

pub(crate) const CURL_MAX_TIME_SECS: u64 = 180;

/// Cloud endpoints must be https: credentials and audio never travel in clear.
pub fn validate_cloud_url(url: &str) -> Result<(), AsrError> {
    let unsafe_url = |reason: &str| AsrError::Cloud {
        provider: "http",
        detail: format!("unsafe cloud URL rejected ({reason})"),
    };
    let loopback = ["http://127.0.0.1", "http://localhost", "http://[::1]"];
    if !url.starts_with("https://") && !loopback.iter().any(|p| url.starts_with(p)) {
        return Err(unsafe_url(
            "only https:// endpoints (or loopback) are allowed",
        ));
    }
    if url.len() > 4096 || url.contains(['\r', '\n', '\0', '"', '\\']) {
        return Err(unsafe_url("control characters or quotes"));
    }
    Ok(())
}

/// Restricts the configurable Aliyun DashScope base URL to the official
/// mainland / international hosts (or loopback for offline tests) so the
/// Bearer API key cannot be redirected to an arbitrary host.
pub fn validate_aliyun_base_url(url: &str) -> Result<(), AsrError> {
    let trimmed = url.trim().trim_end_matches('/');
    validate_cloud_url(trimmed)?;
    let allowed = [
        "https://dashscope.aliyuncs.com",
        "https://dashscope-intl.aliyuncs.com",
        "http://127.0.0.1",
        "http://localhost",
        "http://[::1]",
    ];
    let ok = allowed.iter().any(|prefix| {
        trimmed == *prefix
            || (prefix.starts_with("http://")
                && trimmed
                    .strip_prefix(prefix)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with(':')))
    });
    if !ok {
        return Err(AsrError::Cloud {
            provider: "aliyun",
            detail: format!("disallowed Aliyun base URL host: {trimmed}"),
        });
    }
    Ok(())
}

/// Builds the `-K` config line carrying a URL (never a command-line argument:
/// signed result URLs embed `OSSAccessKeyId` / `Signature`).
pub(crate) fn push_url(cfg: &mut String, url: &str) -> Result<(), AsrError> {
    validate_cloud_url(url)?;
    cfg.push_str(&format!("url = \"{url}\"\n"));
    Ok(())
}

/// Non-2xx response → error whose detail is bounded in size and never echoes
/// the caller's credentials.
pub(crate) fn cloud_error(
    provider: &'static str,
    status: u16,
    body: &[u8],
    secrets: &[&str],
) -> AsrError {
    let text = String::from_utf8_lossy(body);
    let mut detail: String = text.trim().chars().take(512).collect();
    for secret in secrets.iter().filter(|s| !s.is_empty()) {
        detail = detail.replace(secret, "<REDACTED>");
    }
    AsrError::Cloud {
        provider,
        detail: format!("HTTP {status}: {detail}"),
    }
}

/// curl `--max-time` plus the parent-side deadline for a request of
/// `body_len` bytes: the 180 s default, or ~1 Mbit/s upstream for large
/// payloads (Volcengine receives the whole recording base64-encoded).
pub fn request_timeout_secs(body_len: usize) -> u64 {
    CURL_MAX_TIME_SECS.max(30 + (body_len as u64) / 125_000)
}
