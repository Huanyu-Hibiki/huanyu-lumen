//! Frameless, always-on-top, capture-excluded floating Recording HUD and
//! circular live webcam monitor bubble windows.

#![cfg(any(windows, target_os = "macos"))]

use lumen_capture::{CaptureDisplayInfo, CaptureSourceCatalog};
use tauri::{
    Emitter, LogicalPosition, LogicalSize, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
};

use crate::AppState;
use crate::main_thread::{MAIN_THREAD_TIMEOUT, run_on_main_with_timeout};
use crate::region_cmds::close_all_region_windows;
use crate::teleprompter_cmds::{TELEPROMPTER_LABEL, teleprompter_toggle};

pub const HUD_LABEL: &str = "recording-hud";
pub const WEBCAM_LABEL: &str = "webcam-bubble";

pub(crate) const HUD_W: f64 = 568.0;
pub(crate) const HUD_COLLAPSED_H: f64 = 112.0;
pub(crate) const HUD_EXPANDED_H: f64 = 380.0;
const HUD_BOTTOM_MARGIN: f64 = 32.0;
const WEBCAM_SIZE: f64 = 224.0;

pub(crate) fn native_window_handle(win: &WebviewWindow) -> Result<isize, String> {
    #[cfg(windows)]
    {
        Ok(win.hwnd().map_err(|e| e.to_string())?.0 as isize)
    }
    #[cfg(target_os = "macos")]
    {
        Ok(win.ns_window().map_err(|e| e.to_string())? as isize)
    }
}

pub(crate) fn monitor_bounds_of(m: &tauri::Monitor) -> (f64, f64, f64, f64) {
    let scale = m.scale_factor();
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let pos = m.position();
    let size = m.size();
    (
        f64::from(pos.x) / scale,
        f64::from(pos.y) / scale,
        f64::from(size.width) / scale,
        f64::from(size.height) / scale,
    )
}

pub(crate) fn monitor_logical_bounds(app: &tauri::AppHandle) -> Option<(f64, f64, f64, f64)> {
    app.primary_monitor()
        .ok()
        .flatten()
        .map(|m| monitor_bounds_of(&m))
}

fn compute_bottom_center_pos(
    app: &tauri::AppHandle,
    w: f64,
    h: f64,
    margin_bottom: f64,
) -> Option<(f64, f64)> {
    let (mx, my, mw, mh) = monitor_logical_bounds(app)?;
    let x = mx + ((mw - w) * 0.5).max(0.0);
    let y = my + (mh - h - margin_bottom).max(24.0);
    Some((x, y))
}

fn compute_webcam_pos(app: &tauri::AppHandle, h: f64) -> Option<(f64, f64)> {
    let (mx, my, _mw, mh) = monitor_logical_bounds(app)?;
    let x = mx + 48.0;
    let y = my + (mh - h - HUD_COLLAPSED_H - HUD_BOTTOM_MARGIN - 20.0).max(48.0);
    Some((x, y))
}

pub(crate) fn exclude_window_from_capture(win: &WebviewWindow) -> Result<(), String> {
    let handle = native_window_handle(win)?;
    lumen_capture::set_window_capture_excluded(handle, true).map_err(|e| e.to_string())
}

fn restore_main_window(app: &tauri::AppHandle) {
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.unminimize();
        let _ = main.show();
        let _ = main.set_focus();
    }
}

fn open_webcam_window_on_main(app: &tauri::AppHandle) -> Result<(), String> {
    if let Some(win) = app.get_webview_window(WEBCAM_LABEL) {
        let _ = win.show();
        return Ok(());
    }
    let mut builder = WebviewWindowBuilder::new(
        app,
        WEBCAM_LABEL,
        WebviewUrl::App("index.html?mode=webcam".into()),
    )
    .title("huanyu-lumen · Camera")
    .inner_size(WEBCAM_SIZE, WEBCAM_SIZE)
    .decorations(false)
    .transparent(true)
    .always_on_top(true)
    .resizable(false)
    .skip_taskbar(true)
    .shadow(false)
    .visible(false);
    if let Some((x, y)) = compute_webcam_pos(app, WEBCAM_SIZE) {
        builder = builder.position(x, y);
    }
    let win = builder.build().map_err(|e| e.to_string())?;
    if let Err(e) = exclude_window_from_capture(&win) {
        let _ = win.close();
        return Err(e);
    }
    if let Some((x, y)) = compute_webcam_pos(app, WEBCAM_SIZE) {
        let _ = win.set_position(LogicalPosition::new(x, y));
    }
    win.show().map_err(|e| e.to_string())?;
    Ok(())
}

fn open_webcam_window(app: &tauri::AppHandle) -> Result<(), String> {
    let app_clone = app.clone();
    run_on_main_with_timeout(app, MAIN_THREAD_TIMEOUT, move || {
        open_webcam_window_on_main(&app_clone)
    })
}

pub(crate) fn close_floating_window(app: &tauri::AppHandle, label: &str) {
    if let Some(win) = app.get_webview_window(label) {
        let _ = win.close();
    }
}

pub(crate) fn tauri_fallback_displays(app: &tauri::AppHandle) -> Vec<CaptureDisplayInfo> {
    let primary_name = app
        .primary_monitor()
        .ok()
        .flatten()
        .and_then(|m| m.name().cloned());
    let mut displays = Vec::new();
    if let Ok(monitors) = app.available_monitors() {
        for (idx, m) in monitors.into_iter().enumerate() {
            let scale = m.scale_factor().max(1.0);
            let name = m.name().cloned();
            let is_primary = match (&primary_name, &name) {
                (Some(p), Some(n)) => p == n,
                _ => idx == 0,
            };
            let pos = m.position();
            let size = m.size();
            displays.push(CaptureDisplayInfo {
                display_id: idx as u32 + 1,
                label: name.unwrap_or_else(|| format!("Display {}", idx + 1)),
                x: (f64::from(pos.x) / scale).round() as i32,
                y: (f64::from(pos.y) / scale).round() as i32,
                width: (f64::from(size.width) / scale).round().max(1.0) as u32,
                height: (f64::from(size.height) / scale).round().max(1.0) as u32,
                scale_factor: scale,
                is_primary,
            });
        }
    }
    displays
}

#[tauri::command]
pub(crate) async fn capture_list_sources(
    app: tauri::AppHandle,
) -> Result<CaptureSourceCatalog, String> {
    #[cfg(target_os = "macos")]
    {
        let mut catalog = tauri::async_runtime::spawn_blocking(|| {
            lumen_capture::list_capture_sources(std::process::id())
        })
        .await
        .map_err(|e| e.to_string())?;
        if catalog.displays.is_empty() {
            catalog.displays = tauri_fallback_displays(&app);
        }
        Ok(catalog)
    }
    #[cfg(windows)]
    {
        Ok(CaptureSourceCatalog {
            displays: tauri_fallback_displays(&app),
            windows: Vec::new(),
        })
    }
}

pub(crate) fn resize_hud_anchored_bottom(app: &tauri::AppHandle, expanded: bool) {
    let Some(win) = app.get_webview_window(HUD_LABEL) else {
        return;
    };
    let target_h = if expanded {
        HUD_EXPANDED_H
    } else {
        HUD_COLLAPSED_H
    };
    let scale = win
        .scale_factor()
        .ok()
        .filter(|s| s.is_finite() && *s > 0.0)
        .unwrap_or(1.0);
    let cur_pos = win
        .outer_position()
        .ok()
        .map(|p| p.to_logical::<f64>(scale));
    let cur_size = win.inner_size().ok().map(|s| s.to_logical::<f64>(scale));
    let _ = win.set_size(LogicalSize::new(HUD_W, target_h));
    if let (Some(pos), Some(sz)) = (cur_pos, cur_size) {
        let bottom_y = pos.y + sz.height;
        // Anchor against the monitor the HUD actually lives on (not always primary).
        let min_y = win
            .current_monitor()
            .ok()
            .flatten()
            .map(|m| monitor_bounds_of(&m))
            .or_else(|| monitor_logical_bounds(app))
            .map_or(24.0, |(_, my, _, _)| my + 24.0);
        let next_y = (bottom_y - target_h).max(min_y);
        let _ = win.set_position(LogicalPosition::new(pos.x, next_y));
    }
}

#[tauri::command]
pub(crate) async fn hud_set_expanded(app: tauri::AppHandle, expanded: bool) -> Result<(), String> {
    resize_hud_anchored_bottom(&app, expanded);
    Ok(())
}

#[tauri::command]
pub(crate) async fn hud_set_webcam(app: tauri::AppHandle, open: bool) -> Result<bool, String> {
    if open {
        open_webcam_window(&app)?;
        Ok(true)
    } else {
        close_floating_window(&app, WEBCAM_LABEL);
        let _ = app.emit("webcam_closed", serde_json::json!({}));
        Ok(false)
    }
}

#[tauri::command]
pub(crate) async fn hud_open(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    if let Ok(pb) = state.playback.lock()
        && let Some(session) = pb.as_ref()
    {
        session.set_paused(true);
    }
    crate::playback_cmds::set_preview_slot_hidden(&app, &state, true);
    let (default_camera, auto_show_tp) = state
        .settings
        .lock()
        .map(|s| (s.default_camera, s.auto_show_teleprompter))
        .unwrap_or((false, false));

    let app_for_main = app.clone();
    let res = run_on_main_with_timeout(&app, MAIN_THREAD_TIMEOUT, move || {
        if let Some(main) = app_for_main.get_webview_window("main") {
            let _ = main.hide();
        }
        if let Some(win) = app_for_main.get_webview_window(HUD_LABEL) {
            resize_hud_anchored_bottom(&app_for_main, false);
            let _ = win.show();
            let _ = win.set_focus();
        } else {
            let mut builder = WebviewWindowBuilder::new(
                &app_for_main,
                HUD_LABEL,
                WebviewUrl::App("index.html?mode=hud".into()),
            )
            .title("huanyu-lumen · Recording HUD")
            .inner_size(HUD_W, HUD_COLLAPSED_H)
            .decorations(false)
            .transparent(true)
            .always_on_top(true)
            .resizable(false)
            .skip_taskbar(true)
            .shadow(false)
            .visible(false);
            if let Some((x, y)) =
                compute_bottom_center_pos(&app_for_main, HUD_W, HUD_COLLAPSED_H, HUD_BOTTOM_MARGIN)
            {
                builder = builder.position(x, y);
            }
            let win = match builder.build() {
                Ok(w) => w,
                Err(e) => {
                    restore_main_window(&app_for_main);
                    return Err(e.to_string());
                }
            };
            if let Err(e) = exclude_window_from_capture(&win) {
                let _ = win.close();
                restore_main_window(&app_for_main);
                return Err(e);
            }
            if let Some((x, y)) =
                compute_bottom_center_pos(&app_for_main, HUD_W, HUD_COLLAPSED_H, HUD_BOTTOM_MARGIN)
            {
                let _ = win.set_position(LogicalPosition::new(x, y));
            }
            if let Err(e) = win.show() {
                let _ = win.close();
                restore_main_window(&app_for_main);
                return Err(e.to_string());
            }
        }
        if default_camera && let Err(e) = open_webcam_window_on_main(&app_for_main) {
            eprintln!("[lumen-hud] webcam bubble open skipped: {e}");
        }
        if auto_show_tp
            && app_for_main
                .get_webview_window(TELEPROMPTER_LABEL)
                .is_none()
        {
            let _ = teleprompter_toggle(app_for_main.clone());
        }
        Ok(())
    });
    if let Err(e) = res {
        if state.timeline.lock().is_ok_and(|g| g.is_some()) {
            crate::playback_cmds::set_preview_slot_hidden(&app, &state, false);
        }
        return Err(e);
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn hud_close(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    show_main: bool,
    navigate_home: Option<bool>,
) -> Result<(), String> {
    // Never tear down the only stop control while a recording is in flight.
    crate::capture_state::ensure_idle_for_close(&state.capture.snapshot())?;
    close_all_region_windows(&app);
    close_floating_window(&app, HUD_LABEL);
    close_floating_window(&app, WEBCAM_LABEL);
    let _ = app.emit("webcam_closed", serde_json::json!({}));
    if navigate_home.unwrap_or(false) {
        close_floating_window(&app, TELEPROMPTER_LABEL);
        let _ = app.emit("teleprompter_closed", serde_json::json!({}));
        let _ = app.emit("navigate_home", serde_json::json!({}));
    }
    if show_main {
        restore_main_window(&app);
        if !navigate_home.unwrap_or(false) && state.timeline.lock().is_ok_and(|g| g.is_some()) {
            crate::playback_cmds::set_preview_slot_hidden(&app, &state, false);
        }
    }
    Ok(())
}

/// Closes recording overlays, brings `main` back, and notifies it to open the
/// newly finalized `.lumenproj` in the editor paused at `00:00.00`.
pub(crate) fn finish_recording_to_editor(app: &tauri::AppHandle, project_dir: &str) {
    close_all_region_windows(app);
    close_floating_window(app, HUD_LABEL);
    close_floating_window(app, WEBCAM_LABEL);
    close_floating_window(app, TELEPROMPTER_LABEL);
    let _ = app.emit("webcam_closed", serde_json::json!({}));
    let _ = app.emit("teleprompter_closed", serde_json::json!({}));
    restore_main_window(app);
    let _ = app.emit(
        "project_opened",
        serde_json::json!({ "project_dir": project_dir }),
    );
}
