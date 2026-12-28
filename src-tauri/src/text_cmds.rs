//! Tauri IPC commands for `step` editing and transcript-driven linked ripple deletion (M2-3).

#[cfg(any(windows, target_os = "macos"))]
use crate::{AppState, timeline_session};

#[cfg(any(windows, target_os = "macos"))]
fn edit(
    state: &AppState,
    apply: impl FnOnce(
        &mut timeline_session::TimelineSession,
    ) -> Result<
        timeline_session::TimelineState,
        timeline_session::TimelineSessionError,
    >,
) -> Result<serde_json::Value, String> {
    let mut guard = state.timeline.lock().map_err(|e| e.to_string())?;
    let session = guard
        .as_mut()
        .ok_or_else(|| "timeline session unavailable".to_string())?;
    let new_state = apply(session).map_err(|e| e.to_string())?;
    serde_json::to_value(new_state).map_err(|e| e.to_string())
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn timeline_set_step_title(
    state: tauri::State<'_, AppState>,
    step_id: String,
    new_title: String,
) -> Result<serde_json::Value, String> {
    edit(&state, |session| {
        session.set_step_title(&step_id, &new_title)
    })
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn timeline_add_step_at_playhead(
    state: tauri::State<'_, AppState>,
    title: String,
) -> Result<serde_json::Value, String> {
    let playhead = state
        .playback
        .lock()
        .map_err(|e| e.to_string())?
        .as_ref()
        .map_or(0_i64, |s| s.position_us().max(0));
    edit(&state, |session| {
        let ir = session.session_ir();
        let screen_id = ir
            .materials
            .iter()
            .find(|(_, m)| m.kind == lumen_ir::MaterialKind::ScreenVideo)
            .map(|(id, _)| id.clone())
            .unwrap_or_else(|| "m_screen".into());
        let mat_dur = ir
            .materials
            .get(&screen_id)
            .map_or(30_000_000, |m| m.duration_us.0);
        let dur = lumen_ir::timeline_duration(ir).0.max(1);
        let tl_start = playhead.clamp(0, (dur - 1).max(0));
        let tl_end = (tl_start + 2_000_000).min(dur);
        let src_start =
            lumen_ir::project_timeline_to_source(ir, &screen_id, lumen_ir::TimeUs(tl_start))
                .ok_or_else(|| {
                    timeline_session::TimelineSessionError::Rejected(
                        "playhead outside main_video timeline".into(),
                    )
                })?
                .0;
        let src_end =
            lumen_ir::project_timeline_to_source(ir, &screen_id, lumen_ir::TimeUs(tl_end))
                .map(|t| t.0)
                .filter(|&end| end > src_start)
                .unwrap_or_else(|| (src_start + 2_000_000).min(mat_dur));
        let safe_end = src_end.max((src_start + 1).min(mat_dur));
        session.add_step(src_start, safe_end, &title)
    })
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn timeline_set_step_range(
    state: tauri::State<'_, AppState>,
    step_id: String,
    start_us: i64,
    end_us: i64,
) -> Result<serde_json::Value, String> {
    edit(&state, |session| {
        session.set_step_range(&step_id, start_us, end_us)
    })
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn timeline_ripple_delete_range(
    state: tauri::State<'_, AppState>,
    start_us: i64,
    end_us: i64,
) -> Result<serde_json::Value, String> {
    crate::commands::timeline_edit_with_audio_sync(&state, |session| {
        session.ripple_delete_range(start_us, end_us)
    })
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn timeline_delete_transcript_words(
    state: tauri::State<'_, AppState>,
    cue_id: String,
    word_indices: Vec<usize>,
) -> Result<serde_json::Value, String> {
    crate::commands::timeline_edit_with_audio_sync(&state, |session| {
        session.delete_transcript_words(&cue_id, word_indices)
    })
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn timeline_set_camera_cutout(
    state: tauri::State<'_, AppState>,
    cutout: bool,
) -> Result<serde_json::Value, String> {
    edit(&state, |session| session.set_camera_cutout(cutout))
}
