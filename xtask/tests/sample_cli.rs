//! `sample gen` CLI contract: the binary is what CI and humans run, so it is exercised
//! as a process. `--null-encoder` keeps this test portable and fast; the real Media
//! Foundation path is run by the release-mode gate documented in the plan.

use std::process::Command;

use lumen_ir::{DirProjectStore, ProjectPackage};

fn run(args: &[&str]) -> (bool, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(args)
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn sample_gen_writes_a_verified_package() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("CLI.lumenproj");
    let (ok, stdout, stderr) = run(&[
        "sample",
        "gen",
        "--out",
        out.to_str().unwrap(),
        "--null-encoder",
        "--frames",
        "2",
    ]);
    assert!(
        ok,
        "sample gen failed\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(stdout.contains("verified"), "stdout: {stdout}");
    assert!(
        stdout.contains(out.to_str().unwrap()),
        "reports the output path: {stdout}"
    );

    let store = DirProjectStore::open(&out);
    let pkg = ProjectPackage::open_and_verify(&store).unwrap();
    assert_eq!(pkg.manifest.generator.name, "huanyu-lumen-xtask");
    assert_eq!(pkg.manifest.encoder_profile["video"], "null");
    assert_eq!(pkg.project.ir.project_id, "sample-30s-1080p60-v1");
}

#[test]
fn sample_gen_refuses_an_unknown_flag() {
    let dir = tempfile::tempdir().unwrap();
    let (ok, _, stderr) = run(&[
        "sample",
        "gen",
        "--out",
        dir.path().join("X.lumenproj").to_str().unwrap(),
        "--bogus",
    ]);
    assert!(!ok);
    assert!(stderr.contains("--bogus"), "stderr: {stderr}");
}
