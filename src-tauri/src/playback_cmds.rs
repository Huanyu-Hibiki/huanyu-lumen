//! Tauri IPC commands for native preview slot geometry, readiness, and playback control.

#[cfg(any(windows, target_os = "macos"))]
use crate::{AppState, SlotPayload};
#[cfg(windows)]
use crate::{DIAG, diag};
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
