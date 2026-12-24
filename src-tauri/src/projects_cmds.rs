//! Local `.lumenproj` project library management commands for the Home view.

#![cfg(any(windows, target_os = "macos"))]

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use lumen_ir::{ProjectIr, TrackKind, timeline_duration};
use serde::Serialize;

use crate::capture_cmds::{default_recordings_dir, open_project_into_editor};
use crate::timeline_session::{TimelineSession, TimelineState};
use crate::{AppState, SAMPLE_DIR};

#[derive(Debug, Clone, Serialize)]
pub struct ProjectCard {
    pub path: String,
    pub name: String,
    pub duration_us: i64,
    pub modified_ms: u64,
    pub zoom_count: usize,
    pub step_count: usize,
    pub subtitle_count: usize,
    pub has_camera: bool,
}

#[derive(Debug, Serialize)]
pub struct ProjectsOverview {
    pub projects: Vec<ProjectCard>,
    pub projects_dir: String,
    pub sample_available: bool,
}

#[derive(Debug, Serialize)]
pub struct OpenedProject {
    pub project_dir: String,
    pub timeline_state: TimelineState,
}

fn dir_modified_ms(path: &Path) -> u64 {
    let proj_json = path.join("project.json");
    let meta = std::fs::metadata(&proj_json).or_else(|_| std::fs::metadata(path));
    meta.ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as u64)
}

fn read_card(path: &Path) -> Option<ProjectCard> {
    let raw = std::fs::read(path.join("project.json")).ok()?;
    let ir: ProjectIr = serde_json::from_slice(&raw).ok()?;
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(&ir.project_id)
        .to_owned();
    let zoom_count = ir.track(TrackKind::Zoom).map_or(0, |t| t.segments.len());
    let step_count = ir.track(TrackKind::Step).map_or(0, |t| t.segments.len());
    let subtitle_count = ir
        .track(TrackKind::Subtitle)
        .map_or(0, |t| t.segments.len());
    let has_camera = ir
        .materials
        .values()
        .any(|m| m.kind == lumen_ir::MaterialKind::CameraVideo);
    Some(ProjectCard {
        path: path.display().to_string(),
        name,
        duration_us: timeline_duration(&ir).0.max(0),
        modified_ms: dir_modified_ms(path),
        zoom_count,
        step_count,
        subtitle_count,
        has_camera,
    })
}

pub fn scan_projects_dir(dir: &Path) -> Vec<ProjectCard> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut cards = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let is_pkg = p.extension().and_then(|e| e.to_str()) == Some("lumenproj");
        if is_pkg
            && p.join("project.json").is_file()
            && let Some(card) = read_card(&p)
        {
            cards.push(card);
        }
    }
    cards.sort_by_key(|a| std::cmp::Reverse(a.modified_ms));
    cards
}

fn allowed_roots(configured: &str) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let cfg_path = PathBuf::from(configured.trim());
    if !configured.trim().is_empty() {
        roots.push(cfg_path);
    }
    let def = default_recordings_dir();
    if !roots.iter().any(|r| r == &def) {
        roots.push(def);
    }
    roots
}

fn validate_managed_project(target: &Path, roots: &[PathBuf]) -> Result<PathBuf, String> {
    if target.extension().and_then(|e| e.to_str()) != Some("lumenproj") {
        return Err("path is not a .lumenproj package".into());
    }
    let canon = std::fs::canonicalize(target).map_err(|e| e.to_string())?;
    let inside = roots.iter().any(|r| {
        std::fs::canonicalize(r)
            .map(|cr| canon.starts_with(&cr))
            .unwrap_or(false)
    });
    if !inside {
        return Err("refusing to modify project outside configured project directories".into());
    }
    Ok(canon)
}

fn validate_rename_target(new_name: &str) -> Result<String, String> {
    let trimmed = new_name.trim().trim_end_matches(".lumenproj").trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
    {
        return Err("invalid project name".into());
    }
    Ok(format!("{trimmed}.lumenproj"))
}

fn hide_slot(app: &tauri::AppHandle, state: &AppState) {
    crate::playback_cmds::set_preview_slot_hidden(app, state, true);
}

#[tauri::command]
pub(crate) fn projects_list(state: tauri::State<'_, AppState>) -> Result<ProjectsOverview, String> {
    let configured = state
        .settings
        .lock()
        .map_err(|e| e.to_string())?
        .projects_dir
        .clone();
    let roots = allowed_roots(&configured);
    let mut seen = std::collections::HashSet::new();
    let mut projects = Vec::new();
    for root in roots {
        for card in scan_projects_dir(&root) {
            if seen.insert(card.path.clone()) {
                projects.push(card);
            }
        }
    }
    projects.sort_by_key(|a| std::cmp::Reverse(a.modified_ms));
    let sample_available = Path::new(SAMPLE_DIR).join("project.json").is_file();
    Ok(ProjectsOverview {
        projects,
        projects_dir: configured,
        sample_available,
    })
}

#[tauri::command]
pub(crate) fn project_open(
    state: tauri::State<'_, AppState>,
    path: String,
) -> Result<OpenedProject, String> {
    crate::projects_guards::ensure_not_capturing(&state.capture.snapshot(), "open project")?;
    let root = PathBuf::from(path.trim());
    if !root.join("project.json").is_file() {
        return Err("selected directory is not a valid .lumenproj".into());
    }
    state.asr.cancel_transcription();
    let timeline_state = open_project_into_editor(
        &root,
        &state.timeline,
        &state.playback,
        state.playback_muted,
    )?;
    Ok(OpenedProject {
        project_dir: root.display().to_string(),
        timeline_state,
    })
}

#[tauri::command]
pub(crate) fn project_open_sample(
    state: tauri::State<'_, AppState>,
) -> Result<OpenedProject, String> {
    crate::projects_guards::ensure_not_capturing(&state.capture.snapshot(), "open sample")?;
    let root = PathBuf::from(SAMPLE_DIR);
    if !root.join("project.json").is_file() {
        return Err("sample project is not available".into());
    }
    state.asr.cancel_transcription();
    // Open sample in memory so shared fixture stays unmodified.
    let session = TimelineSession::open_package(&root).map_err(|e| e.to_string())?;
    let ir = session.ir_snapshot();
    let timeline_state = session.state();
    let pb = match crate::playback::PlaybackSession::open_project(&root, &ir, state.playback_muted)
    {
        Ok(mut p) => {
            p.set_paused(true);
            let _ = p.start_playback();
            Some(p)
        }
        Err(e) => {
            eprintln!("[lumen] sample playback unavailable: {e}");
            None
        }
    };
    *state.timeline.lock().map_err(|e| e.to_string())? = Some(session);
    *state.playback.lock().map_err(|e| e.to_string())? = pb;
    Ok(OpenedProject {
        project_dir: root.display().to_string(),
        timeline_state,
    })
}

#[tauri::command]
pub(crate) fn project_close(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    crate::projects_guards::ensure_not_capturing(&state.capture.snapshot(), "close project")?;
    state.asr.cancel_transcription();
    if let Ok(mut pb) = state.playback.lock() {
        if let Some(s) = pb.as_ref() {
            s.set_paused(true);
        }
        *pb = None;
    }
    *state.timeline.lock().map_err(|e| e.to_string())? = None;
    hide_slot(&app, &state);
    Ok(())
}

#[tauri::command]
pub(crate) fn project_rename(
    state: tauri::State<'_, AppState>,
    path: String,
    new_name: String,
) -> Result<String, String> {
    let configured = state
        .settings
        .lock()
        .map_err(|e| e.to_string())?
        .projects_dir
        .clone();
    let canon = validate_managed_project(Path::new(&path), &allowed_roots(&configured))?;
    let open_root = state
        .timeline
        .lock()
        .map_err(|e| e.to_string())?
        .as_ref()
        .map(|s| s.root().to_path_buf());
    crate::projects_guards::ensure_rename_allowed(
        &canon,
        open_root.as_deref(),
        &state.capture.snapshot(),
    )?;
    let file_name = validate_rename_target(&new_name)?;
    let dest = canon
        .parent()
        .ok_or_else(|| "missing parent directory".to_string())?
        .join(file_name);
    if dest == canon {
        return Ok(canon.display().to_string());
    }
    if dest.exists() {
        return Err("a project with that name already exists".into());
    }
    std::fs::rename(&canon, &dest).map_err(|e| e.to_string())?;
    Ok(dest.display().to_string())
}

#[tauri::command]
pub(crate) fn project_delete(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    path: String,
) -> Result<(), String> {
    let configured = state
        .settings
        .lock()
        .map_err(|e| e.to_string())?
        .projects_dir
        .clone();
    let canon = validate_managed_project(Path::new(&path), &allowed_roots(&configured))?;
    crate::projects_guards::ensure_delete_allowed(&canon, &state.capture.snapshot())?;
    let is_open = state
        .timeline
        .lock()
        .map_err(|e| e.to_string())?
        .as_ref()
        .is_some_and(|s| std::fs::canonicalize(s.root()).ok().as_ref() == Some(&canon));
    if is_open {
        project_close(app, state)?;
    }
    std::fs::remove_dir_all(&canon).map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) fn project_reveal(path: String) -> Result<(), String> {
    let p = Path::new(&path);
    if !p.exists() {
        return Err("project path does not exist".into());
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg("-R")
            .arg(p)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(windows)]
    {
        std::process::Command::new("explorer")
            .arg(format!("/select,{}", p.display()))
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_rename_and_rejects_escape_paths() {
        assert_eq!(validate_rename_target("Demo").unwrap(), "Demo.lumenproj");
        assert_eq!(
            validate_rename_target("Demo.lumenproj").unwrap(),
            "Demo.lumenproj"
        );
        assert!(validate_rename_target("../evil").is_err());
        assert!(validate_rename_target("a/b").is_err());
        assert!(validate_rename_target("   ").is_err());

        let base = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let outside_pkg = outside.path().join("x.lumenproj");
        std::fs::create_dir_all(&outside_pkg).unwrap();
        assert!(validate_managed_project(&outside_pkg, &[base.path().to_path_buf()]).is_err());

        let inside_pkg = base.path().join("ok.lumenproj");
        std::fs::create_dir_all(&inside_pkg).unwrap();
        assert!(validate_managed_project(&inside_pkg, &[base.path().to_path_buf()]).is_ok());
    }
}
