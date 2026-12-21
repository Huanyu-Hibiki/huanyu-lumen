//! Guardrail contract tests. Every fixture is a literal on-disk truth source;
//! nothing here re-derives expectations from the implementation's own formulas.

use std::fs;
use std::path::PathBuf;

use tempfile::TempDir;
use xtask::{Finding, Severity, check_guardrails};

/// Creates a root that is clean except for what a test deliberately plants.
fn fixture(name: &str) -> TempDir {
    let dir = tempfile::Builder::new().prefix(name).tempdir().unwrap();
    fs::write(dir.path().join("AGENTS.md"), b"# ok\n").unwrap();
    dir
}

/// Keeps only the findings of one rule so tests assert on exactly the behaviour under test.
fn rule(findings: Vec<Finding>, rule: &str) -> Vec<Finding> {
    findings.into_iter().filter(|f| f.rule == rule).collect()
}

#[test]
fn agents_md_over_4kb_is_rejected_by_bytes_not_chars() {
    let root = fixture("agents-bytes");
    // 1500 CJK characters = 4500 UTF-8 bytes: over the 4 KB ceiling even
    // though it is well under 4096 *characters*.
    let oversize = "字".repeat(1500);
    fs::write(root.path().join("AGENTS.md"), oversize).unwrap();

    let hits = rule(check_guardrails(root.path()), "agents-md-size");
    assert_eq!(hits.len(), 1, "expected exactly one size finding");
    assert_eq!(hits[0].severity, Severity::Error);
    assert_eq!(hits[0].path, PathBuf::from("AGENTS.md"));
}

#[test]
fn agents_md_at_exactly_4kb_passes() {
    let root = fixture("agents-at-limit");
    fs::write(root.path().join("AGENTS.md"), vec![b'a'; 4096]).unwrap();
    assert!(rule(check_guardrails(root.path()), "agents-md-size").is_empty());
}

#[test]
fn missing_agents_md_is_an_error_not_a_silent_pass() {
    let root = fixture("agents-missing");
    fs::remove_file(root.path().join("AGENTS.md")).unwrap();
    let hits = rule(check_guardrails(root.path()), "agents-md-size");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].severity, Severity::Error);
}

/// Writes a Rust file of exactly `lines` comment lines, creating parents.
fn write_lines(root: &TempDir, rel: &str, lines: usize) {
    let path = root.path().join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, "// l\n".repeat(lines)).unwrap();
}

#[test]
fn source_file_over_400_lines_is_a_warning() {
    let root = fixture("src-len");
    write_lines(&root, "crates/foo/src/lib.rs", 401);
    let hits = rule(check_guardrails(root.path()), "source-file-length");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].severity, Severity::Warning);
    assert_eq!(hits[0].path, PathBuf::from("crates/foo/src/lib.rs"));
}

const FFMPEG_CONFIG: &str = "third_party/ffmpeg/buildconf.txt";

/// Decision L3 literal list: a strict-LGPL FFmpeg build must contain none of these.
const BANNED_TOKENS: [&str; 4] = ["--enable-gpl", "--enable-nonfree", "libx264", "libx265"];

fn write_ffmpeg_config(root: &TempDir, body: &str) {
    let path = root.path().join(FFMPEG_CONFIG);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
}

#[test]
fn ffmpeg_build_config_with_gpl_components_is_rejected() {
    for token in BANNED_TOKENS {
        let root = fixture("ffmpeg-banned");
        write_ffmpeg_config(&root, &format!("--prefix=/opt/ffmpeg\n{token}\n"));
        let hits = rule(check_guardrails(root.path()), "ffmpeg-lgpl-only");
        assert_eq!(hits.len(), 1, "token `{token}` must be rejected");
        assert_eq!(hits[0].severity, Severity::Error, "token `{token}`");
        assert_eq!(hits[0].path, PathBuf::from(FFMPEG_CONFIG));
    }
}

#[test]
fn ffmpeg_build_config_that_disables_gpl_components_is_clean() {
    // An LGPL build script may explicitly *disable* GPL parts; that is not a violation.
    let root = fixture("ffmpeg-disable");
    write_ffmpeg_config(&root, "--disable-gpl\n--disable-libx264\n--enable-shared\n");
    assert!(rule(check_guardrails(root.path()), "ffmpeg-lgpl-only").is_empty());
}
