//! Thin exit-code wrapper around `xtask::check_guardrails`.
//!
//! Usage: `cargo xtask check-guardrails [--root <path>]`
//! Exit code is non-zero when any `Error` finding exists; warnings never fail.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use xtask::{Severity, check_guardrails};

fn main() -> ExitCode {
    let root = parse_root(std::env::args().skip(1));
    let findings = check_guardrails(&root);

    for f in &findings {
        let severity = match f.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        println!("{severity}: {} {}: {}", f.rule, f.path.display(), f.message);
    }

    let errors = findings
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .count();
    let warnings = findings.len() - errors;
    println!("guardrails: {errors} error(s), {warnings} warning(s)");

    if errors == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// `--root <path>` overrides the repository root; default is the parent of this
/// crate's manifest directory, which is the workspace root.
fn parse_root(args: impl Iterator<Item = String>) -> PathBuf {
    let mut root = None;
    let mut args = args;
    while let Some(arg) = args.next() {
        if arg == "--root" {
            root = args.next();
        }
    }
    root.map(PathBuf::from).unwrap_or_else(|| {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("xtask always lives inside the workspace")
            .to_path_buf()
    })
}
