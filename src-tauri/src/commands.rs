//! Tauri IPC commands for timeline editing and export.

#[cfg(any(windows, target_os = "macos"))]
use crate::{AppState, SAMPLE_DIR, export_diag, export_project, timeline_session};

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn timeline_state(
    state: tauri::State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    let guard = state.timeline.lock().map_err(|e| e.to_string())?;
    guard
        .as_ref()
        .ok_or_else(|| "timeline session unavailable".to_string())
        .map(|session| serde_json::to_value(session.state()).expect("state serializes"))
}

#[cfg(any(windows, target_os = "macos"))]
fn timeline_edit(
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
pub(crate) fn timeline_edit_with_audio_sync(
    state: &AppState,
    apply: impl FnOnce(
        &mut timeline_session::TimelineSession,
    ) -> Result<
        timeline_session::TimelineState,
        timeline_session::TimelineSessionError,
    >,
) -> Result<serde_json::Value, String> {
    let (ir_opt, value) = {
        let mut guard = state.timeline.lock().map_err(|e| e.to_string())?;
        let session = guard
            .as_mut()
            .ok_or_else(|| "timeline session unavailable".to_string())?;
        let before_sig = crate::playback_audio::audio_projection_signature(session.session_ir());
        let new_state = apply(session).map_err(|e| e.to_string())?;
        let after_sig = crate::playback_audio::audio_projection_signature(session.session_ir());
        let ir = (before_sig != after_sig).then(|| session.ir_snapshot());
        let value = serde_json::to_value(new_state).map_err(|e| e.to_string())?;
        (ir, value)
    };
    if let Some(ir) = ir_opt {
        crate::playback_audio::sync_playback_audio(&state.playback, &ir);
    }
    Ok(value)
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn timeline_split(
    state: tauri::State<'_, AppState>,
    t_us: i64,
) -> Result<serde_json::Value, String> {
    timeline_edit_with_audio_sync(&state, |session| session.split(t_us))
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn timeline_delete(
    state: tauri::State<'_, AppState>,
    segment_id: String,
) -> Result<serde_json::Value, String> {
    timeline_edit_with_audio_sync(&state, |session| session.delete(&segment_id))
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn timeline_set_speed(
    state: tauri::State<'_, AppState>,
    segment_id: String,
    speed: f64,
) -> Result<serde_json::Value, String> {
    timeline_edit_with_audio_sync(&state, |session| session.set_speed(&segment_id, speed))
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn timeline_move_at_px(
    state: tauri::State<'_, AppState>,
    segment_id: String,
    drop_px: f64,
    px_per_second: f64,
    scroll_us: i64,
) -> Result<serde_json::Value, String> {
    timeline_edit_with_audio_sync(&state, |session| {
        session.move_at_px(&segment_id, drop_px, px_per_second, scroll_us)
    })
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn timeline_set_subtitle_text(
    state: tauri::State<'_, AppState>,
    cue_id: String,
    expected_text: Option<String>,
    new_text: String,
) -> Result<serde_json::Value, String> {
    timeline_edit(&state, |session| {
        session.set_subtitle_text(&cue_id, expected_text.as_deref(), &new_text)
    })
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn timeline_set_subtitle_range(
    state: tauri::State<'_, AppState>,
    cue_id: String,
    start_us: i64,
    end_us: i64,
) -> Result<serde_json::Value, String> {
    timeline_edit(&state, |session| {
        session.set_subtitle_range(&cue_id, start_us, end_us)
    })
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn timeline_split_subtitle(
    state: tauri::State<'_, AppState>,
    cue_id: String,
    split_source_us: i64,
) -> Result<serde_json::Value, String> {
    timeline_edit(&state, |session| {
        session.split_subtitle(&cue_id, split_source_us)
    })
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn timeline_merge_subtitles(
    state: tauri::State<'_, AppState>,
    first_cue_id: String,
    second_cue_id: String,
) -> Result<serde_json::Value, String> {
    timeline_edit(&state, |session| {
        session.merge_subtitles(&first_cue_id, &second_cue_id)
    })
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn timeline_resolve_subtitle_correction(
    state: tauri::State<'_, AppState>,
    cue_id: String,
    word_index: usize,
    accept: bool,
) -> Result<serde_json::Value, String> {
    timeline_edit(&state, |session| {
        session.resolve_subtitle_correction(&cue_id, word_index, accept)
    })
}

/// Projects the timeline playhead window into `Source Time` before persisting
/// a `user_manual` zoom cue (never stores Timeline Time as a SourceAnchor).
#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn timeline_add_manual_zoom(
    state: tauri::State<'_, AppState>,
    rect: [f32; 4],
) -> Result<serde_json::Value, String> {
    let playhead = state
        .playback
        .lock()
        .map_err(|e| e.to_string())?
        .as_ref()
        .map_or(-1_i64, |s| s.position_us());
    let paths = {
        let guard = state.timeline.lock().map_err(|e| e.to_string())?;
        guard
            .as_ref()
            .map(crate::preview_layout::session_framing_paths)
    };
    let framing_inputs = paths
        .as_ref()
        .map(|(cur, cam)| crate::preview_layout::load_framing_inputs(Some(cur), cam.as_deref()))
        .unwrap_or_else(|| crate::preview_layout::load_framing_inputs(None, None));
    timeline_edit(&state, |session| {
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
        let tl_start = (center - 1_000_000).clamp(0, (dur - 2_000_000).max(0));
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
        let src_at_playhead =
            lumen_ir::project_timeline_to_source(ir, &screen_id, lumen_ir::TimeUs(center))
                .map_or(src_start, |t| t.0);
        let video_aspect = ir
            .materials
            .get(&screen_id)
            .and_then(|m| Some(m.width? as f32 / m.height?.max(1) as f32))
            .unwrap_or(16.0 / 9.0);
        let framing = crate::preview_layout::resolve_active_framing(
            ir,
            &framing_inputs,
            &screen_id,
            center,
            src_at_playhead,
            video_aspect,
        );
        let mapped = crate::preview_layout::slot_rect_to_source_uv(
            &ir.canvas,
            video_aspect,
            framing.camera_layout,
            framing.has_camera,
            framing.viewport,
            rect,
            false,
        );
        session.add_manual_zoom(src_start, safe_end, mapped)
    })
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn timeline_set_camera_layout(
    state: tauri::State<'_, AppState>,
    layout: String,
) -> Result<serde_json::Value, String> {
    timeline_edit(&state, |session| session.set_camera_layout(&layout))
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn timeline_set_canvas_layout(
    state: tauri::State<'_, AppState>,
    aspect: String,
    framing_mode: Option<String>,
) -> Result<serde_json::Value, String> {
    let parsed_mode = match framing_mode.as_deref() {
        None => None,
        Some("fit_card") => Some(lumen_ir::FramingMode::FitCard),
        Some("smart_crop") => Some(lumen_ir::FramingMode::SmartCrop),
        Some(other) => return Err(format!("unknown framing_mode: {other}")),
    };
    timeline_edit(&state, |session| {
        session.set_canvas_layout(&aspect, parsed_mode)
    })
}

#[cfg(any(windows, target_os = "macos"))]
fn project_export_dir(project_root: &std::path::Path) -> std::path::PathBuf {
    if project_root == std::path::Path::new(SAMPLE_DIR) {
        export_diag::diag_out_dir(project_root)
    } else {
        project_root.join(".cache/exports")
    }
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) async fn export_current_project(
    state: tauri::State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    let (project_root, ir) = {
        let guard = state.timeline.lock().map_err(|e| e.to_string())?;
        let session = guard
            .as_ref()
            .ok_or_else(|| "timeline session unavailable".to_string())?;
        (session.root().to_path_buf(), session.ir_snapshot())
    };
    let out_dir = project_export_dir(&project_root);
    let _ = std::fs::create_dir_all(&out_dir);
    let out = out_dir.join("lumen-ui-export.mp4");
    tauri::async_runtime::spawn_blocking(move || {
        let t0 = std::time::Instant::now();
        let r = export_project::export_project(&project_root, &ir, &out, 24_000_000)
            .map_err(|e| e.to_string())?;
        Ok(serde_json::json!({
            "out_path": r.path.display().to_string(),
            "frames": r.frames,
            "wall_secs": t0.elapsed().as_secs_f64(),
            "ssim_frame0": r.ssim_frame0,
        }))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn export_current_srt(
    state: tauri::State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    let (project_root, ir) = {
        let guard = state.timeline.lock().map_err(|e| e.to_string())?;
        let session = guard
            .as_ref()
            .ok_or_else(|| "timeline session unavailable".to_string())?;
        (session.root().to_path_buf(), session.ir_snapshot())
    };
    let srt = lumen_ir::export_srt(&ir);
    let out_dir = project_export_dir(&project_root);
    let _ = std::fs::create_dir_all(&out_dir);
    let out = out_dir.join("lumen-ui-export.srt");
    std::fs::write(&out, &srt).map_err(|e| e.to_string())?;
    Ok(serde_json::json!({
        "out_path": out.display().to_string(),
        "bytes": srt.len(),
    }))
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn timeline_undo(
    state: tauri::State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    timeline_edit_with_audio_sync(&state, |session| session.undo())
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn timeline_redo(
    state: tauri::State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    timeline_edit_with_audio_sync(&state, |session| session.redo())
}
