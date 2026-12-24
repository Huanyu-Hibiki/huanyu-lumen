//! Tauri IPC commands for preview slot layout, timeline editing, playback, and export.

#[cfg(any(windows, target_os = "macos"))]
use crate::{
    AppState, SAMPLE_DIR, SLOT_MARGIN, SLOT_MIN_H, SLOT_MIN_W, STAGE_ASPECT, SlotPayload,
    export_diag, export_project, timeline_session,
};
#[cfg(windows)]
use crate::{DIAG, diag};
#[cfg(not(any(windows, target_os = "macos")))]
use crate::{SAMPLE_DIR, SLOT_MARGIN, SLOT_MIN_H, SLOT_MIN_W, STAGE_ASPECT, export_diag};

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn sync_preview_slot(
    #[cfg_attr(windows, allow(unused_variables))] app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    slot: SlotPayload,
) -> Result<(), String> {
    if !slot.x.is_finite()
        || !slot.y.is_finite()
        || !slot.width.is_finite()
        || !slot.height.is_finite()
        || slot.width < 16.0
        || slot.height < 16.0
    {
        return Ok(());
    }
    #[cfg(windows)]
    {
        let guard = state.child_hwnd.lock().map_err(|e| e.to_string())?;
        if let Some(hwnd) = *guard {
            lumen_render::place_child_slot(hwnd, slot.x, slot.y, slot.width, slot.height, slot.dpr)
                .map_err(|e| e.to_string())?;
            let parent = *state.parent_window.lock().map_err(|e| e.to_string())?;
            if let Some(d) = DIAG.get() {
                diag::record_placement(d, parent, hwnd, &slot);
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        let handle = state.mac_slot.lock().map_err(|e| e.to_string())?.clone();
        if let Some(h) = handle {
            app.run_on_main_thread(move || {
                if let Err(e) = lumen_render::place_mac_slot_on_main(
                    &h,
                    slot.x,
                    slot.y,
                    slot.width,
                    slot.height,
                ) {
                    eprintln!("[huanyu-lumen] place_mac_slot_on_main failed: {e}");
                }
            })
            .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

#[tauri::command]
pub(crate) fn preview_slot_size(stage_width: f64, stage_height: f64) -> (f64, f64) {
    crate::preview_layout::fit_stage(
        stage_width,
        stage_height,
        STAGE_ASPECT,
        SLOT_MARGIN,
        SLOT_MIN_W,
        SLOT_MIN_H,
    )
}

#[tauri::command]
pub(crate) fn report_ready(handle: tauri::AppHandle) -> Result<(), String> {
    export_diag::on_frontend_ready(&handle, std::path::Path::new(SAMPLE_DIR));
    Ok(())
}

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
#[tauri::command]
pub(crate) fn timeline_split(
    state: tauri::State<'_, AppState>,
    t_us: i64,
) -> Result<serde_json::Value, String> {
    timeline_edit(&state, |session| session.split(t_us))
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn timeline_delete(
    state: tauri::State<'_, AppState>,
    segment_id: String,
) -> Result<serde_json::Value, String> {
    timeline_edit(&state, |session| session.delete(&segment_id))
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn timeline_set_speed(
    state: tauri::State<'_, AppState>,
    segment_id: String,
    speed: f64,
) -> Result<serde_json::Value, String> {
    timeline_edit(&state, |session| session.set_speed(&segment_id, speed))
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
    timeline_edit(&state, |session| {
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
pub(crate) fn set_preview_slot_hidden(app: &tauri::AppHandle, state: &AppState, hidden: bool) {
    #[cfg(windows)]
    {
        let _ = app;
        if let Ok(guard) = state.child_hwnd.lock()
            && let Some(hwnd) = *guard
        {
            lumen_render::set_child_slot_visible(hwnd, !hidden);
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(guard) = state.mac_slot.lock()
            && let Some(h) = guard.clone()
        {
            let _ = app.run_on_main_thread(move || {
                let _ = lumen_render::set_mac_slot_hidden_on_main(&h, hidden);
            });
        }
    }
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn hide_preview_slot(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    set_preview_slot_hidden(&app, &state, true);
    Ok(())
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn playback_position_us(state: tauri::State<'_, AppState>) -> Result<i64, String> {
    Ok(state
        .playback
        .lock()
        .map_err(|e| e.to_string())?
        .as_ref()
        .map_or(-1, |session| session.position_us()))
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn playback_status(
    state: tauri::State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    let guard = state.playback.lock().map_err(|e| e.to_string())?;
    let payload = guard.as_ref().map_or_else(
        || {
            serde_json::json!({
                "position_us": 0,
                "paused": true,
                "duration_us": 0,
            })
        },
        |s| {
            serde_json::json!({
                "position_us": s.position_us().max(0),
                "paused": s.is_paused(),
                "duration_us": s.duration_us(),
            })
        },
    );
    Ok(payload)
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn playback_seek(state: tauri::State<'_, AppState>, t_us: i64) -> Result<(), String> {
    if let Some(session) = state.playback.lock().map_err(|e| e.to_string())?.as_mut() {
        session.seek_to(t_us);
    }
    Ok(())
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn playback_toggle_pause(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<bool, String> {
    use tauri::Emitter as _;
    let mut guard = state.playback.lock().map_err(|e| e.to_string())?;
    let Some(s) = guard.as_mut() else {
        return Ok(true);
    };
    let paused = s.toggle_pause();
    let _ = app.emit(
        "playback_state",
        serde_json::json!({
            "position_us": s.position_us().max(0),
            "paused": paused,
            "duration_us": s.duration_us(),
        }),
    );
    Ok(paused)
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn timeline_undo(
    state: tauri::State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    timeline_edit(&state, |session| session.undo())
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn timeline_redo(
    state: tauri::State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    timeline_edit(&state, |session| session.redo())
}
