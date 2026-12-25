//! Argument parsing and safe telemetry loading for `lumen context` (V2-7).

use std::fs::File;
use std::io::{ErrorKind, Read};
use std::path::Path;

use lumen_ir::context::attach_telemetry;
use lumen_ir::{ContextQuery, MaterialKind, ProjectContext, ProjectIr, TimeUs};

use crate::{CliError, USAGE, err};

const MAX_TELEMETRY_BYTES: u64 = 64 * 1024 * 1024;

pub(crate) struct ContextArgs {
    pub proj: String,
    pub out: Option<String>,
    pub timeline_range: Option<[TimeUs; 2]>,
}

pub(crate) fn parse_context_args(rest: &[String]) -> Result<ContextArgs, CliError> {
    let mut proj: Option<String> = None;
    let mut out: Option<String> = None;
    let mut timeline_range: Option<[TimeUs; 2]> = None;
    let mut i = 0;
    while i < rest.len() {
        match rest[i].as_str() {
            "--out" => {
                out = Some(
                    rest.get(i + 1)
                        .ok_or_else(|| err("USAGE", "--out requires a file path"))?
                        .clone(),
                );
                i += 2;
            }
            "--timeline-range" => {
                let raw = rest
                    .get(i + 1)
                    .ok_or_else(|| err("USAGE", "--timeline-range requires <start_us>:<end_us>"))?;
                timeline_range = Some(parse_timeline_range(raw)?);
                i += 2;
            }
            other if proj.is_none() && !other.starts_with("--") => {
                proj = Some(other.to_owned());
                i += 1;
            }
            _ => return Err(err("USAGE", USAGE)),
        }
    }
    let proj = proj.ok_or_else(|| err("USAGE", USAGE))?;
    Ok(ContextArgs {
        proj,
        out,
        timeline_range,
    })
}

fn parse_timeline_range(spec: &str) -> Result<[TimeUs; 2], CliError> {
    let (start_str, end_str) = spec.split_once(':').ok_or_else(|| {
        err(
            "INVALID_ARGUMENT",
            format!("invalid --timeline-range `{spec}`: expected <start_us>:<end_us>"),
        )
    })?;
    if end_str.contains(':') {
        return Err(err(
            "INVALID_ARGUMENT",
            format!("invalid --timeline-range `{spec}`: expected <start_us>:<end_us>"),
        ));
    }
    let start = start_str.parse::<i64>().map_err(|_| {
        err(
            "INVALID_ARGUMENT",
            format!("invalid --timeline-range start `{start_str}`: expected integer microseconds"),
        )
    })?;
    let end = end_str.parse::<i64>().map_err(|_| {
        err(
            "INVALID_ARGUMENT",
            format!("invalid --timeline-range end `{end_str}`: expected integer microseconds"),
        )
    })?;
    if start > end {
        return Err(err(
            "INVALID_ARGUMENT",
            format!("invalid --timeline-range `{spec}`: start must be <= end"),
        ));
    }
    Ok([TimeUs(start), TimeUs(end)])
}

pub(crate) fn enrich_context(
    ctx: &mut ProjectContext,
    root: &Path,
    ir: &ProjectIr,
    query: ContextQuery,
) -> Result<(), CliError> {
    let Some(screen_material_id) = ir
        .materials
        .iter()
        .find(|(_, m)| m.kind == MaterialKind::ScreenVideo)
        .map(|(id, _)| id.as_str())
    else {
        return Ok(());
    };
    let semantic_bytes = read_telemetry_bytes(root, &ir.telemetry.semantic)?;
    let input_bytes = read_telemetry_bytes(root, &ir.telemetry.input)?;
    attach_telemetry(
        ctx,
        ir,
        query,
        screen_material_id,
        &semantic_bytes,
        &input_bytes,
    );
    Ok(())
}

fn validate_rel_path(rel_path: &str) -> Result<(), CliError> {
    if rel_path.is_empty()
        || rel_path.contains('\\')
        || rel_path.starts_with('/')
        || rel_path.split('/').any(|c| {
            c.is_empty()
                || matches!(c, "." | "..")
                || c.eq_ignore_ascii_case(".cache")
                || c.contains(':')
        })
    {
        return Err(err(
            "UNSAFE_PATH",
            format!("telemetry path `{rel_path}` must stay within the project root"),
        ));
    }
    Ok(())
}

/// Reads a telemetry file strictly inside `root`, treating absent files as empty.
fn read_telemetry_bytes(root: &Path, rel_path: &str) -> Result<Vec<u8>, CliError> {
    validate_rel_path(rel_path)?;
    let full = root.join(rel_path);
    let meta = match std::fs::symlink_metadata(&full) {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(err("PACKAGE_ERROR", format!("{rel_path}: {e}"))),
    };
    let canon_root = root
        .canonicalize()
        .map_err(|e| err("PACKAGE_ERROR", format!("{}: {e}", root.display())))?;
    let canon_full = full.canonicalize().map_err(|e| {
        if meta.file_type().is_symlink() {
            err(
                "UNSAFE_PATH",
                format!("{rel_path}: symlink target cannot be verified: {e}"),
            )
        } else {
            err("PACKAGE_ERROR", format!("{rel_path}: {e}"))
        }
    })?;
    if !canon_full.starts_with(&canon_root) {
        return Err(err(
            "UNSAFE_PATH",
            format!("{rel_path}: path escapes project root"),
        ));
    }
    let canon_meta = match std::fs::metadata(&canon_full) {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(err("PACKAGE_ERROR", format!("{rel_path}: {e}"))),
    };
    if !canon_meta.is_file() {
        return Err(err(
            "UNSAFE_PATH",
            format!("{rel_path}: telemetry path must be a regular file"),
        ));
    }
    let file = match File::open(&canon_full) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(err("PACKAGE_ERROR", format!("{rel_path}: {e}"))),
    };
    let mut buf = Vec::new();
    file.take(MAX_TELEMETRY_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| err("PACKAGE_ERROR", format!("{rel_path}: {e}")))?;
    if (buf.len() as u64) > MAX_TELEMETRY_BYTES {
        return Err(err(
            "TELEMETRY_TOO_LARGE",
            format!("{rel_path}: exceeds {MAX_TELEMETRY_BYTES} byte limit"),
        ));
    }
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_telemetry_returns_empty_and_traversal_is_rejected() {
        let tmp = tempfile::tempdir().unwrap();
        let bytes = read_telemetry_bytes(tmp.path(), "telemetry/missing.jsonl").unwrap();
        assert!(bytes.is_empty());

        for bad in [
            "",
            "../secret.jsonl",
            "telemetry/../secret.jsonl",
            "/etc/passwd",
            "telemetry\\semantic.jsonl",
            "C:secret.jsonl",
            ".CACHE/secret.jsonl",
        ] {
            let err = read_telemetry_bytes(tmp.path(), bad).unwrap_err();
            assert_eq!(err.code, "UNSAFE_PATH", "expected rejection for `{bad}`");
        }
        std::fs::create_dir_all(tmp.path().join("telemetry/dir.jsonl")).unwrap();
        assert_eq!(
            read_telemetry_bytes(tmp.path(), "telemetry/dir.jsonl")
                .unwrap_err()
                .code,
            "UNSAFE_PATH"
        );
    }

    #[test]
    fn parse_timeline_range_accepts_signed_bounds_and_rejects_malformed() {
        assert_eq!(
            parse_timeline_range("0:100").unwrap(),
            [TimeUs(0), TimeUs(100)]
        );
        assert_eq!(
            parse_timeline_range("-10:10").unwrap(),
            [TimeUs(-10), TimeUs(10)]
        );
        for bad in ["10:5", "10", "1:2:3", "a:5", "5:b", ":5", "5:"] {
            assert_eq!(
                parse_timeline_range(bad).unwrap_err().code,
                "INVALID_ARGUMENT",
                "bad range `{bad}`"
            );
        }
    }
}
