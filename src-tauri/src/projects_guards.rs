//! Pure lifecycle guards for project library mutations (`project_open`,
//! `project_close`, `project_rename`, `project_delete`). Kept free of
//! `tauri::State` so every rule is unit-testable directly.

#![cfg(any(windows, target_os = "macos"))]

use std::path::Path;

use crate::capture_state::CaptureSnapshot;

fn path_matches(a: &Path, b: &str) -> bool {
    let bp = Path::new(b);
    if a == bp {
        return true;
    }
    matches!(
        (std::fs::canonicalize(a), std::fs::canonicalize(bp)),
        (Ok(ca), Ok(cb)) if ca == cb
    )
}

pub(crate) fn ensure_not_capturing(snap: &CaptureSnapshot, action: &str) -> Result<(), String> {
    if snap.recording || snap.finalizing {
        return Err(format!("cannot {action} while recording or finalizing"));
    }
    Ok(())
}

pub(crate) fn ensure_rename_allowed(
    target: &Path,
    open_root: Option<&Path>,
    snap: &CaptureSnapshot,
) -> Result<(), String> {
    if open_root.is_some_and(|r| path_matches(target, &r.display().to_string())) {
        return Err("cannot rename the currently open project; return Home first".into());
    }
    if snap.ocr_running
        && snap
            .project_dir
            .as_deref()
            .is_some_and(|p| path_matches(target, p))
    {
        return Err("cannot rename project while OCR enrichment is running".into());
    }
    Ok(())
}

pub(crate) fn ensure_delete_allowed(target: &Path, snap: &CaptureSnapshot) -> Result<(), String> {
    ensure_not_capturing(snap, "delete project")?;
    if snap.ocr_running
        && snap
            .project_dir
            .as_deref()
            .is_some_and(|p| path_matches(target, p))
    {
        return Err("cannot delete project while OCR enrichment is running".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guards_block_project_mutations_during_capture_open_and_ocr() {
        let dir = tempfile::tempdir().unwrap();
        let pkg = dir.path().join("demo.lumenproj");
        std::fs::create_dir_all(&pkg).unwrap();

        let rec = CaptureSnapshot {
            recording: true,
            ..Default::default()
        };
        assert!(ensure_not_capturing(&rec, "open project").is_err());
        assert!(ensure_delete_allowed(&pkg, &rec).is_err());

        let fin = CaptureSnapshot {
            finalizing: true,
            ..Default::default()
        };
        assert!(ensure_not_capturing(&fin, "close project").is_err());

        let ocr = CaptureSnapshot {
            ocr_running: true,
            project_dir: Some(pkg.display().to_string()),
            ..Default::default()
        };
        assert!(ensure_rename_allowed(&pkg, None, &ocr).is_err());
        assert!(ensure_delete_allowed(&pkg, &ocr).is_err());

        let idle = CaptureSnapshot::default();
        assert!(ensure_rename_allowed(&pkg, Some(&pkg), &idle).is_err());
        assert!(ensure_rename_allowed(&pkg, None, &idle).is_ok());
        assert!(ensure_delete_allowed(&pkg, &idle).is_ok());
    }
}
