//! Tauri IPC wrappers around [`crate::asr_service::AsrService`].

#[cfg(any(windows, target_os = "macos"))]
use std::path::Path;

#[cfg(any(windows, target_os = "macos"))]
use lumen_asr::LanguageHint;

#[cfg(any(windows, target_os = "macos"))]
use crate::AppState;

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn asr_overview(state: tauri::State<'_, AppState>) -> Result<serde_json::Value, String> {
    let settings = state.settings.lock().map_err(|e| e.to_string())?.clone();
    serde_json::to_value(state.asr.overview_for(&settings)).map_err(|e| e.to_string())
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn asr_import_model(
    state: tauri::State<'_, AppState>,
    model_id: String,
    source_path: String,
) -> Result<serde_json::Value, String> {
    let status = state
        .asr
        .import_model_offline(&model_id, Path::new(&source_path))?;
    serde_json::to_value(status).map_err(|e| e.to_string())
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn asr_download_model(
    state: tauri::State<'_, AppState>,
    model_id: String,
) -> Result<(), String> {
    state.asr.start_model_download(&model_id)
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn asr_cancel_download(state: tauri::State<'_, AppState>) -> Result<(), String> {
    state.asr.cancel_model_download();
    Ok(())
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn asr_remove_model(
    state: tauri::State<'_, AppState>,
    model_id: String,
) -> Result<(), String> {
    state.asr.remove_model(&model_id)
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn asr_start_transcribe(
    state: tauri::State<'_, AppState>,
    model_id: String,
    language: Option<String>,
) -> Result<u64, String> {
    let (project_root, ir) = {
        let guard = state.timeline.lock().map_err(|e| e.to_string())?;
        let session = guard
            .as_ref()
            .ok_or_else(|| "timeline session unavailable".to_string())?;
        (session.root().to_path_buf(), session.ir_snapshot())
    };
    let lang = match language.as_deref().map(str::trim) {
        None | Some("") | Some("auto") => LanguageHint::Auto,
        Some(code) => LanguageHint::Code(code.to_owned()),
    };
    let settings = state.settings.lock().map_err(|e| e.to_string())?.clone();
    state
        .asr
        .start_transcription_for(&settings, &project_root, &ir, &model_id, lang)
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn asr_cancel_transcribe(state: tauri::State<'_, AppState>) -> Result<(), String> {
    state.asr.cancel_transcription();
    Ok(())
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn asr_poll_status(
    state: tauri::State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    let mut guard = state.timeline.lock().map_err(|e| e.to_string())?;
    let timeline = guard
        .as_mut()
        .ok_or_else(|| "timeline session unavailable".to_string())?;
    let root = timeline.root().to_path_buf();
    let res = state.asr.poll_and_apply(&root, timeline)?;
    serde_json::to_value(res).map_err(|e| e.to_string())
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn asr_calibrate_subtitles(
    state: tauri::State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    let mut guard = state.timeline.lock().map_err(|e| e.to_string())?;
    let timeline = guard
        .as_mut()
        .ok_or_else(|| "timeline session unavailable".to_string())?;
    let sem_rel = timeline.ir_snapshot().telemetry.semantic;
    let sem_path = timeline.root().join(sem_rel);
    let sem_bytes = std::fs::read(&sem_path).map_err(|e| e.to_string())?;
    let (changes, new_state) = timeline
        .calibrate_subtitles(&sem_bytes)
        .map_err(|e| e.to_string())?;
    serde_json::to_value(serde_json::json!({
        "changes": changes,
        "state": new_state,
    }))
    .map_err(|e| e.to_string())
}
