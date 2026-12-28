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
                // Safety: `main` owns the `NSWindow` and `invalidate()` runs on destroy.
                if let Err(e) = unsafe {
                    lumen_render::place_mac_slot_on_main(
                        &h,
                        slot.x,
                        slot.y,
                        slot.width,
                        slot.height,
                    )
                } {
                    eprintln!("[huanyu-lumen] place_mac_slot_on_main failed: {e}");
                }
            })
            .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn preview_slot_size(
    state: tauri::State<'_, AppState>,
    stage_width: f64,
    stage_height: f64,
) -> (f64, f64) {
    let aspect = state
        .timeline
        .lock()
        .ok()
        .and_then(|g| {
            g.as_ref().map(|s| {
                let c = &s.session_ir().canvas;
                let ratio = c.width as f64 / c.height.max(1) as f64;
                if ratio.is_finite() && ratio > 0.0 {
                    ratio
                } else {
                    STAGE_ASPECT
                }
            })
        })
        .unwrap_or(STAGE_ASPECT);
    crate::preview_layout::fit_stage(
        stage_width,
        stage_height,
        aspect,
        SLOT_MARGIN,
        SLOT_MIN_W,
        SLOT_MIN_H,
    )
}

#[cfg(not(any(windows, target_os = "macos")))]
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
                // Safety: `main` owns the `NSWindow` and `invalidate()` runs on destroy.
                let _ = unsafe { lumen_render::set_mac_slot_hidden_on_main(&h, hidden) };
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
pub(crate) fn show_preview_slot(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    set_preview_slot_hidden(&app, &state, false);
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

/// Computes the clamped microsecond timestamp after stepping `delta_frames`
/// from `current_us` using integer frame-index rounding so repeated steps never drift.
#[cfg(any(windows, target_os = "macos", test))]
pub(crate) fn step_frame_us(current_us: i64, duration_us: i64, fps: u32, delta_frames: i32) -> i64 {
    // Integer frame-index rounding (i128 intermediates): no f64 on the TimeUs path,
    // and repeated single-frame steps land exactly on frame boundaries.
    let fps = i128::from(fps.max(1));
    let cur_frame = ((i128::from(current_us.max(0)) * fps) + 500_000) / 1_000_000;
    let next_frame = (cur_frame + i128::from(delta_frames)).max(0);
    let next_us = ((next_frame * 1_000_000) + fps / 2) / fps;
    i64::try_from(next_us)
        .unwrap_or(i64::MAX)
        .clamp(0, duration_us.max(0))
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn playback_seek(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    t_us: i64,
) -> Result<(), String> {
    use tauri::Emitter as _;
    let mut guard = state.playback.lock().map_err(|e| e.to_string())?;
    let Some(session) = guard.as_mut() else {
        return Ok(());
    };
    session.seek_to(t_us);
    let pos = session.position_us().max(0);
    let paused = session.is_paused();
    let duration_us = session.duration_us();
    let _ = app.emit("playhead", pos);
    let _ = app.emit(
        "playback_state",
        serde_json::json!({
            "position_us": pos,
            "paused": paused,
            "duration_us": duration_us,
        }),
    );
    Ok(())
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn playback_step_frame(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    delta_frames: i32,
    fps: Option<u32>,
) -> Result<serde_json::Value, String> {
    use tauri::Emitter as _;
    let timeline_fps = state
        .timeline
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|s| s.session_ir().canvas.fps))
        .filter(|&f| f > 0);
    let resolved_fps = timeline_fps.or(fps).unwrap_or(60).max(1);
    let mut guard = state.playback.lock().map_err(|e| e.to_string())?;
    let Some(session) = guard.as_mut() else {
        return Ok(serde_json::json!({
            "position_us": 0,
            "paused": true,
            "duration_us": 0,
            "fps": resolved_fps,
        }));
    };
    session.set_paused(true);
    let next_us = step_frame_us(
        session.position_us(),
        session.duration_us(),
        resolved_fps,
        delta_frames,
    );
    session.seek_to(next_us);
    let payload = serde_json::json!({
        "position_us": next_us,
        "paused": true,
        "duration_us": session.duration_us(),
        "fps": resolved_fps,
    });
    let _ = app.emit("playhead", next_us);
    let _ = app.emit("playback_state", payload.clone());
    Ok(payload)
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

#[cfg(test)]
mod tests {
    use super::step_frame_us;

    #[test]
    fn frame_stepping_is_drift_free_and_clamped() {
        let mut pos = 0_i64;
        for _ in 0..60 {
            pos = step_frame_us(pos, 10_000_000, 60, 1);
        }
        assert_eq!(pos, 1_000_000);
        assert_eq!(step_frame_us(pos, 10_000_000, 60, -1), 983_333);
        assert_eq!(step_frame_us(0, 10_000_000, 60, -1), 0);
        assert_eq!(step_frame_us(9_990_000, 10_000_000, 60, 10), 10_000_000);

        let mut pos30 = 0_i64;
        for _ in 0..30 {
            pos30 = step_frame_us(pos30, 5_000_000, 30, 1);
        }
        assert_eq!(pos30, 1_000_000);
    }
}
