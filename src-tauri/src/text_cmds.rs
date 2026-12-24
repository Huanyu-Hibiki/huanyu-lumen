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
    edit(&state, |session| {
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
    edit(&state, |session| {
        session.delete_transcript_words(&cue_id, word_indices)
    })
}

/// Projects the playhead window into `Source Time` before persisting a Tier 2
/// annotation segment (never stores Timeline Time as a SourceAnchor).
#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn timeline_add_annotation(
    state: tauri::State<'_, AppState>,
    kind: String,
    rect: [f32; 4],
    color: Option<String>,
    strength: Option<f32>,
) -> Result<serde_json::Value, String> {
    let ann_kind = match kind.as_str() {
        "blur" => lumen_ir::AnnotationKind::Blur,
        "mosaic" => lumen_ir::AnnotationKind::Mosaic,
        "highlight" => lumen_ir::AnnotationKind::Highlight,
        "arrow" => lumen_ir::AnnotationKind::Arrow,
        other => return Err(format!("unknown annotation kind: {other}")),
    };
    let playhead = state
        .playback
        .lock()
        .map_err(|e| e.to_string())?
        .as_ref()
        .map_or(-1_i64, |s| s.position_us());
    let color = color.unwrap_or_else(|| "#f59e0b".into());
    let strength = strength.unwrap_or(0.65);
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
        let center = if playhead >= 0 {
            playhead.min(dur)
        } else {
            (dur / 2).min(3_000_000)
        };
        let tl_start = (center - 1_000_000).clamp(0, (dur - 3_000_000).max(0));
        let tl_end = (tl_start + 3_000_000).min(dur);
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
                .unwrap_or_else(|| (src_start + 3_000_000).min(mat_dur));
        let safe_end = src_end.max((src_start + 1).min(mat_dur));
        let zoom = lumen_ir::eval_zoom(ir, &screen_id, lumen_ir::TimeUs(src_start));
        let video_aspect = ir
            .materials
            .get(&screen_id)
            .and_then(|m| Some(m.width? as f32 / m.height?.max(1) as f32))
            .unwrap_or(16.0 / 9.0);
        let mapped = crate::preview_layout::slot_rect_to_source_uv(
            &ir.canvas,
            video_aspect,
            zoom,
            rect,
            ann_kind == lumen_ir::AnnotationKind::Arrow,
        );
        session.add_annotation(src_start, safe_end, ann_kind, mapped, &color, strength)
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
