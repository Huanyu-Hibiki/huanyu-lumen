//! Tests for the `curl` transport seam. The two regression tests below
//! (`multipart_secrets_never_enter_argv`, `large_stdout_is_drained_while_polling`)
//! are the red loops for the 2026-12-24 code review Must-Fix items.

use super::*;

fn field(name: &str, value: &str) -> MultipartField {
    MultipartField {
        name: name.into(),
        value: value.into(),
    }
}

fn argv_strings(cmd: &Command) -> Vec<String> {
    cmd.get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect()
}

#[test]
fn rejects_curl_config_header_injection() {
    assert!(build_curl_header_config(&[("Authorization", "Bearer ok")]).is_ok());
    assert!(build_curl_header_config(&[("X-Key", "bad\nurl = evil")]).is_err());
    assert!(build_curl_header_config(&[("X-Key", "bad\"quote")]).is_err());
}

/// OSS upload credentials (`OSSAccessKeyId` / `Signature` / `policy`) must travel
/// through a `0600` config file, never through the process argument list.
#[test]
fn multipart_secrets_never_enter_argv() {
    let mut guards = TempFileGuard::new();
    let secret = "SECRETSIGNATUREBASE64==";
    let (cmd, _) = post_multipart_command(
        &mut guards,
        "https://oss.example.com",
        &[
            field("Signature", secret),
            field("key", "dir/lumen-audio.wav"),
        ],
        "file",
        "lumen-audio.wav",
        b"RIFF",
    )
    .unwrap();
    let argv = argv_strings(&cmd);
    assert!(
        !argv
            .iter()
            .any(|a| a.contains(secret) || a.contains("dir/lumen-audio.wav")),
        "text fields leaked into argv: {argv:?}"
    );
    // Every text field travels through the 0600 config file referenced by `-K`.
    let cfg_path = argv
        .iter()
        .position(|a| a == "-K")
        .and_then(|i| argv.get(i + 1))
        .expect("-K config path in argv");
    let cfg = std::fs::read_to_string(cfg_path).unwrap();
    assert!(
        cfg.contains("form-string = \"Signature=SECRETSIGNATUREBASE64==\""),
        "{cfg}"
    );
    assert!(
        cfg.contains("form-string = \"key=dir/lumen-audio.wav\""),
        "{cfg}"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(cfg_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "config file must be owner-only");
    }
    #[cfg(windows)]
    {
        assert!(
            crate::is_owner_only_dacl(std::path::Path::new(cfg_path)).unwrap(),
            "config file must have protected owner-only DACL on Windows"
        );
    }
}

#[test]
fn rejects_unsafe_multipart_fields() {
    assert!(build_curl_form_config(&[field("Signature", "abc/+==")]).is_ok());
    assert!(build_curl_form_config(&[field("Signature", "a\"b")]).is_err());
    assert!(build_curl_form_config(&[field("Signature", "a\\b")]).is_err());
    assert!(build_curl_form_config(&[field("Signature", "a\nb")]).is_err());
    assert!(build_curl_form_config(&[field("na=me", "v")]).is_err());
}

/// A body larger than the OS pipe buffer must not deadlock the parent while it
/// polls `try_wait`; `curl` blocks on a full pipe until someone reads it.
#[cfg(unix)]
#[test]
fn large_stdout_is_drained_while_polling() {
    use std::io::Write as _;
    use std::os::unix::fs::PermissionsExt;

    let dir = std::env::temp_dir().join(format!("lumen-asr-pipe-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("fake-curl.sh");
    let mut f = std::fs::File::create(&script).unwrap();
    // 200 KiB of body followed by the `-w` status trailer, then exit 0.
    f.write_all(
        b"#!/bin/sh\ndd if=/dev/zero bs=1024 count=200 2>/dev/null | tr '\\0' 'a'\nprintf '\\n200'\n",
    )
    .unwrap();
    drop(f);
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

    let mut cmd = Command::new(&script);
    let started = Instant::now();
    let res = run_curl_with_cancel(&mut cmd, &CancelToken::new(), Duration::from_secs(3));
    let _ = std::fs::remove_dir_all(&dir);
    let resp = res.expect("large stdout must be drained, not time out");
    assert_eq!(resp.status, 200);
    assert_eq!(resp.body.len(), 200 * 1024);
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "draining must finish well before the timeout"
    );
}

/// End-to-end check against the real `curl`: the `0600` config file syntax
/// (`form-string = "name=value"`) is accepted and the field reaches the server.
#[test]
fn real_curl_sends_form_fields_from_config_file() {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    if Command::new(curl_binary())
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("[skip] {} not available", curl_binary());
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = Vec::new();
        let mut tmp = [0u8; 4096];
        loop {
            let n = stream.read(&mut tmp).unwrap();
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&tmp[..n]);
            let text = String::from_utf8_lossy(&buf);
            if let Some(head_end) = text.find("\r\n\r\n")
                && let Some(cl) = text[..head_end].lines().find_map(|l| {
                    l.strip_prefix("content-length: ")
                        .or_else(|| l.strip_prefix("Content-Length: "))
                })
                && let Ok(len) = cl.trim().parse::<usize>()
                && buf.len() >= head_end + 4 + len
            {
                break;
            }
        }
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            .unwrap();
        buf
    });
    let secret = "SECRETSIGNATUREBASE64==";
    let mut guards = TempFileGuard::new();
    let (mut cmd, _) = post_multipart_command(
        &mut guards,
        &format!("http://127.0.0.1:{port}/upload"),
        &[
            field("Signature", secret),
            field("key", "dir/lumen-audio.wav"),
        ],
        "file",
        "lumen-audio.wav",
        b"RIFF-audio",
    )
    .unwrap();
    let resp = run_curl_with_cancel(&mut cmd, &CancelToken::new(), Duration::from_secs(20))
        .expect("real curl must accept the config file");
    let received = server.join().unwrap();
    let text = String::from_utf8_lossy(&received);
    assert_eq!(resp.status, 200);
    assert!(
        text.contains("name=\"Signature\""),
        "field missing in request"
    );
    assert!(text.contains(secret), "field value missing in request");
    assert!(text.contains("name=\"key\""), "second field missing");
}

// ---- 2026-12-24 review, Should-Fix batch -----------------------------------------

fn config_referenced_by(cmd: &Command) -> String {
    let argv = argv_strings(cmd);
    let path = argv
        .iter()
        .position(|a| a == "-K")
        .and_then(|i| argv.get(i + 1))
        .expect("-K config path in argv");
    std::fs::read_to_string(path).unwrap()
}

/// Signed result URLs (`transcription_url` carries `OSSAccessKeyId`/`Signature`
/// query parameters) must not appear in the process argument list either.
#[test]
fn urls_travel_through_the_config_file_not_argv() {
    let mut guards = TempFileGuard::new();
    let url = "https://signed.example.com/res.json?OSSAccessKeyId=id&Signature=SECRET";
    let cmd = get_command(&mut guards, url, &[]).unwrap();
    let argv = argv_strings(&cmd);
    assert!(
        !argv.iter().any(|a| a.contains("SECRET")),
        "url leaked into argv: {argv:?}"
    );
    assert!(config_referenced_by(&cmd).contains(url));
}

#[test]
fn non_https_urls_are_rejected() {
    assert!(validate_cloud_url("https://dashscope.aliyuncs.com/api/v1/tasks/1").is_ok());
    assert!(validate_cloud_url("http://evil.example/x").is_err());
    assert!(validate_cloud_url("file:///etc/passwd").is_err());
    assert!(validate_cloud_url("https://x/\r\nurl = evil").is_err());
}

#[test]
fn cloud_errors_are_truncated_and_redacted() {
    let body = format!("{} api_key=sk-secret-123", "x".repeat(5000));
    let err = cloud_error("aliyun", 400, body.as_bytes(), &["sk-secret-123"]).to_string();
    assert!(
        err.len() < 700,
        "error body must be truncated: {} chars",
        err.len()
    );
    assert!(!err.contains("sk-secret-123"));
}

#[test]
fn timeout_grows_with_payload_size() {
    assert_eq!(request_timeout_secs(0), 180);
    assert_eq!(request_timeout_secs(1 << 20), 180);
    // 300 MB at ~1 Mbit/s upstream needs far longer than the 180 s default.
    assert!(request_timeout_secs(300 << 20) > 2_000);
}

#[test]
fn config_debug_output_never_contains_credentials() {
    let aliyun = crate::cloud_aliyun::AliyunConfig {
        api_key: "sk-secret-aliyun".into(),
        model: "m".into(),
        base_url: "https://d".into(),
    };
    assert!(
        !format!("{aliyun:?}").contains("sk-secret-aliyun"),
        "{aliyun:?}"
    );
    let volc = crate::cloud_volc::VolcengineConfig {
        app_id: "app-1".into(),
        access_token: "tok-secret".into(),
        resource_id: "r".into(),
        endpoint: "https://e".into(),
    };
    assert!(!format!("{volc:?}").contains("tok-secret"), "{volc:?}");
    let f = field("Signature", "sig-secret");
    assert!(!format!("{f:?}").contains("sig-secret"), "{f:?}");
}

#[test]
fn whisper_backend_label_follows_observed_stderr() {
    use crate::whisper_cli::detect_whisper_backend;
    assert_eq!(
        detect_whisper_backend("whisper_backend_init: using Metal backend\n", true),
        "whisper-metal"
    );
    // GPU requested but the binary did not report Metal: it ran on the CPU.
    assert_eq!(detect_whisper_backend("", true), "whisper-cpu");
    assert_eq!(
        detect_whisper_backend("whisper_backend_init: using Metal backend\n", false),
        "whisper-cpu"
    );
}

#[test]
fn aliyun_base_url_allowlist_blocks_arbitrary_hosts() {
    assert!(validate_aliyun_base_url("https://dashscope.aliyuncs.com").is_ok());
    assert!(validate_aliyun_base_url("https://dashscope-intl.aliyuncs.com/").is_ok());
    assert!(validate_aliyun_base_url("http://127.0.0.1:8080").is_ok());
    assert!(validate_aliyun_base_url("https://evil.example.com").is_err());
    assert!(validate_aliyun_base_url("https://dashscope.aliyuncs.com.evil.com").is_err());
}

#[test]
fn temp_file_guard_deletes_allocated_files_on_drop() {
    let path = {
        let mut guard = TempFileGuard::new();
        let p = guard.alloc("drop-test", b"secret-body").unwrap();
        assert!(p.is_file());
        p
    };
    assert!(!path.exists(), "TempFileGuard must delete files on drop");
}

#[cfg(unix)]
#[test]
fn run_curl_with_cancel_terminates_promptly() {
    let cancel = CancelToken::new();
    let trigger = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(120));
        trigger.cancel();
    });
    let mut cmd = Command::new("/bin/sleep");
    cmd.arg("10");
    let started = Instant::now();
    let res = run_curl_with_cancel(&mut cmd, &cancel, Duration::from_secs(5));
    assert!(matches!(res, Err(AsrError::Cancelled)));
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "cancel must abort child promptly"
    );
}
