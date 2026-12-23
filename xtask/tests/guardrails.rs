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

fn write_file(root: &TempDir, rel: &str, body: &str) {
    let path = root.path().join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
}

#[test]
fn ci_npm_lockfile_missing_is_rejected() {
    let root = fixture("ci-npm-missing");
    write_file(
        &root,
        ".github/workflows/ci.yml",
        "steps:\n  - uses: actions/setup-node@v4\n    with:\n      cache: npm\n  - run: npm ci\n",
    );
    let hits = rule(check_guardrails(root.path()), "ci-npm-lockfile");
    assert_eq!(
        hits.len(),
        1,
        "expected one ci-npm-lockfile error: {hits:?}"
    );
    assert_eq!(hits[0].severity, Severity::Error);
    assert_eq!(hits[0].path, PathBuf::from(".github/workflows/ci.yml"));
}

#[test]
fn ci_npm_lockfile_present_passes() {
    let root = fixture("ci-npm-ok");
    write_file(
        &root,
        ".github/workflows/ci.yml",
        "steps:\n  - uses: actions/setup-node@v4\n    with:\n      cache: npm\n  - run: npm ci\n",
    );
    write_file(&root, "package-lock.json", "{}\n");
    assert!(rule(check_guardrails(root.path()), "ci-npm-lockfile").is_empty());
}

#[test]
fn tauri_bundle_missing_paths_are_rejected() {
    let root = fixture("tauri-bundle-missing");
    write_file(
        &root,
        "src-tauri/tauri.conf.json",
        r#"{
  "bundle": {
    "active": true,
    "licenseFile": "../LICENSE",
    "icon": ["icons/icon.ico"],
    "resources": {
      "../THIRD_PARTY_NOTICES": "notices/THIRD_PARTY_NOTICES"
    }
  }
}"#,
    );
    let hits = rule(check_guardrails(root.path()), "tauri-bundle-paths");
    assert_eq!(hits.len(), 3, "expected 3 missing path errors: {hits:?}");
    assert!(hits.iter().all(|f| f.severity == Severity::Error));
}

#[test]
fn tauri_bundle_existing_paths_pass() {
    let root = fixture("tauri-bundle-ok");
    write_file(
        &root,
        "src-tauri/tauri.conf.json",
        r#"{
  "bundle": {
    "active": true,
    "licenseFile": "../LICENSE",
    "icon": ["icons/icon.ico"],
    "resources": {
      "../THIRD_PARTY_NOTICES": "notices/THIRD_PARTY_NOTICES"
    }
  }
}"#,
    );
    write_file(&root, "LICENSE", "AGPL\n");
    write_file(&root, "THIRD_PARTY_NOTICES", "notices\n");
    write_file(&root, "src-tauri/icons/icon.ico", "ico");
    assert!(rule(check_guardrails(root.path()), "tauri-bundle-paths").is_empty());
}

#[test]
fn lumen_ir_forbidden_runtime_dep_is_rejected() {
    let forbidden = [
        "wgpu",
        "tokio",
        "windows",
        "objc2-foundation",
        "lumen-media",
    ];
    for dep in forbidden {
        let root = fixture("ir-dep-bad");
        write_file(
            &root,
            "crates/lumen-ir/Cargo.toml",
            &format!("[package]\nname = \"lumen-ir\"\n\n[dependencies]\n{dep} = \"1\"\n"),
        );
        let hits = rule(check_guardrails(root.path()), "lumen-ir-pure-deps");
        assert_eq!(hits.len(), 1, "dep `{dep}` must be rejected: {hits:?}");
        assert_eq!(hits[0].severity, Severity::Error);
    }
}

#[test]
fn lumen_ir_pure_deps_and_dev_deps_pass() {
    let root = fixture("ir-dep-ok");
    write_file(
        &root,
        "crates/lumen-ir/Cargo.toml",
        "[package]\nname = \"lumen-ir\"\n\n[dependencies]\nserde = \"1\"\npinyin = \"0.10\"\nsha2 = \"0.10\"\nthiserror = \"2\"\n\n[dev-dependencies]\ntempfile = \"3\"\nproptest = \"1\"\n",
    );
    assert!(rule(check_guardrails(root.path()), "lumen-ir-pure-deps").is_empty());
}

#[test]
fn i18n_asymmetric_keys_and_empty_values_are_rejected() {
    let root = fixture("i18n-bad");
    write_file(
        &root,
        "src/i18n.ts",
        r#"const STRINGS = {
  "zh-CN": {
    onlyZh: "仅中文",
    emptyKey: "",
    shared: "共享",
  },
  en: {
    onlyEn: "Only EN",
    emptyKey: "ok",
    shared: "Shared",
  },
} as const;
"#,
    );
    let hits = rule(check_guardrails(root.path()), "i18n-key-parity");
    assert_eq!(
        hits.len(),
        3,
        "expected 3 i18n parity/empty errors: {hits:?}"
    );
    assert!(hits.iter().all(|f| f.severity == Severity::Error));
}

#[test]
fn i18n_matching_zh_and_en_keys_pass() {
    let root = fixture("i18n-ok");
    write_file(
        &root,
        "src/i18n.ts",
        r#"const STRINGS = {
  "zh-CN": {
    playBtn: "播放",
    pauseBtn: "暂停",
  },
  en: {
    playBtn: "Play",
    pauseBtn: "Pause",
  },
} as const;
"#,
    );
    assert!(rule(check_guardrails(root.path()), "i18n-key-parity").is_empty());
}
