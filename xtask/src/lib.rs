//! Engineering guardrails for the `huanyu-lumen` repository.
//!
//! Single deep entry point: [`check_guardrails`] walks a repository root and
//! returns every violation. The `xtask` binary is a thin exit-code wrapper.

pub mod cross_ssim;
mod repo_checks;
pub mod sample;

use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub severity: Severity,
    pub rule: &'static str,
    /// Path relative to the repository root, always with `/` separators.
    pub path: PathBuf,
    pub message: String,
}

/// Hard ceiling for the repository entry document (plan M0-1: `AGENTS.md <= 4 KB`).
const AGENTS_MD_MAX_BYTES: usize = 4096;

/// Soft hint for new source files (plan M0-1). Violations warn, never fail the gate.
const SOURCE_LINE_HINT: usize = 400;
/// Product source roots. `experiments/` and `.scratch/` are deliberately absent.
const SOURCE_ROOTS: &[&str] = &["crates", "xtask", "src-tauri/src"];
/// Build or vendored trees never contain first-party source.
const SKIPPED_DIRS: &[&str] = &["target", "node_modules", "dist"];

/// Conventional location of `ffmpeg -buildconf` output once an LGPL build is vendored (M1-4).
const FFMPEG_CONFIG: &str = "third_party/ffmpeg/buildconf.txt";
/// Decision L3 literal list: a strict-LGPL FFmpeg build must contain none of these.
const BANNED_FFMPEG_TOKENS: [&str; 4] = ["--enable-gpl", "--enable-nonfree", "libx264", "libx265"];

/// Scans `root` for guardrail violations. Empty result means all gates pass.
pub fn check_guardrails(root: &std::path::Path) -> Vec<Finding> {
    let mut findings = Vec::new();
    check_agents_md_size(root, &mut findings);
    check_source_file_length(root, &mut findings);
    check_ffmpeg_lgpl_only(root, &mut findings);
    repo_checks::check_ci_npm_lockfile(root, &mut findings);
    repo_checks::check_tauri_bundle_paths(root, &mut findings);
    repo_checks::check_lumen_ir_pure_deps(root, &mut findings);
    repo_checks::check_i18n_key_parity(root, &mut findings);
    findings
}

fn check_ffmpeg_lgpl_only(root: &std::path::Path, out: &mut Vec<Finding>) {
    let Ok(text) = std::fs::read_to_string(root.join(FFMPEG_CONFIG)) else {
        return;
    };
    for (idx, line) in text.lines().enumerate() {
        // Only *enabled* components violate; `--disable-libx264` is a legitimate LGPL flag.
        let enabled_only = strip_disable_flags(line);
        for token in BANNED_FFMPEG_TOKENS {
            if enabled_only.contains(token) {
                out.push(Finding {
                    severity: Severity::Error,
                    rule: "ffmpeg-lgpl-only",
                    path: PathBuf::from(FFMPEG_CONFIG),
                    message: format!(
                        "line {} contains `{token}`; only a strict LGPL build (no GPL/nonfree) is allowed",
                        idx + 1
                    ),
                });
            }
        }
    }
}

/// Removes every `--disable-<flag>` occurrence so negative flags cannot trigger a match.
fn strip_disable_flags(line: &str) -> String {
    let mut rest = line;
    let mut kept = String::new();
    while let Some(pos) = rest.find("--disable-") {
        kept.push_str(&rest[..pos]);
        let tail = &rest[pos..];
        let end = tail.find(char::is_whitespace).unwrap_or(tail.len());
        rest = &tail[end..];
    }
    kept.push_str(rest);
    kept
}

pub(crate) fn rel(root: &std::path::Path, path: &std::path::Path) -> PathBuf {
    let rel = path.strip_prefix(root).unwrap_or(path);
    PathBuf::from(rel.to_string_lossy().replace('\\', "/"))
}

fn check_source_file_length(root: &std::path::Path, out: &mut Vec<Finding>) {
    for base in SOURCE_ROOTS {
        walk_rs(&root.join(base), root, out);
    }
}

fn walk_rs(dir: &std::path::Path, root: &std::path::Path, out: &mut Vec<Finding>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let is_dir = path.is_dir();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if is_dir {
            if !SKIPPED_DIRS.contains(&name.as_ref()) {
                walk_rs(&path, root, out);
            }
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| matches!(ext, "rs" | "m" | "mm" | "c" | "h"))
        {
            let lines = std::fs::read_to_string(&path)
                .map(|text| text.lines().count())
                .unwrap_or(0);
            if lines > SOURCE_LINE_HINT {
                out.push(Finding {
                    severity: Severity::Warning,
                    rule: "source-file-length",
                    path: rel(root, &path),
                    message: format!(
                        "{lines} lines exceeds the {SOURCE_LINE_HINT}-line hint; consider splitting"
                    ),
                });
            }
        }
    }
}

fn check_agents_md_size(root: &std::path::Path, out: &mut Vec<Finding>) {
    let Ok(bytes) = std::fs::read(root.join("AGENTS.md")) else {
        out.push(Finding {
            severity: Severity::Error,
            rule: "agents-md-size",
            path: PathBuf::from("AGENTS.md"),
            message: "AGENTS.md is missing; the repository entry document is mandatory".into(),
        });
        return;
    };
    if bytes.len() > AGENTS_MD_MAX_BYTES {
        out.push(Finding {
            severity: Severity::Error,
            rule: "agents-md-size",
            path: PathBuf::from("AGENTS.md"),
            message: format!(
                "{} bytes exceeds the {AGENTS_MD_MAX_BYTES}-byte ceiling; move detail into docs/ and leave pointers",
                bytes.len()
            ),
        });
    }
}
