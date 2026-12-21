//! Black-box CLI contract: the binary is the gate CI actually runs, so it is
//! exercised as a process with a planted fixture, never through the library.

use std::fs;
use std::process::Command;

use tempfile::TempDir;

fn run(root: &std::path::Path) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(["check-guardrails", "--root"])
        .arg(root)
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

fn fixture(name: &str) -> TempDir {
    let dir = tempfile::Builder::new().prefix(name).tempdir().unwrap();
    fs::write(dir.path().join("AGENTS.md"), b"# ok\n").unwrap();
    dir
}

#[test]
fn cli_exits_nonzero_and_names_the_rule_on_error() {
    let root = fixture("cli-error");
    fs::write(root.path().join("AGENTS.md"), vec![b'a'; 4097]).unwrap();
    let (ok, stdout) = run(root.path());
    assert!(!ok, "an Error finding must fail the gate");
    assert!(stdout.contains("agents-md-size"), "stdout was: {stdout}");
}

#[test]
fn cli_exits_zero_when_only_warnings() {
    let root = fixture("cli-warn");
    let path = root.path().join("crates/foo/src/lib.rs");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, "// l\n".repeat(401)).unwrap();
    let (ok, stdout) = run(root.path());
    assert!(
        ok,
        "a Warning must never fail the gate; stdout was: {stdout}"
    );
    assert!(
        stdout.contains("source-file-length"),
        "stdout was: {stdout}"
    );
}
