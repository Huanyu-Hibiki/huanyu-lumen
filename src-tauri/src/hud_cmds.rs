//! Frameless, always-on-top, capture-excluded floating Recording HUD and
//! circular live webcam monitor bubble windows.

#![cfg(any(windows, target_os = "macos"))]

use serde::Serialize;
use tauri::{Emitter, LogicalPosition, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

use crate::AppState;
use crate::teleprompter_cmds::{TELEPROMPTER_LABEL, teleprompter_toggle};

pub const HUD_LABEL: &str = "recording-hud";
pub const WEBCAM_LABEL: &str = "webcam-bubble";

const HUD_W: f64 = 640.0;
const HUD_H: f64 = 96.0;
const HUD_BOTTOM_MARGIN: f64 = 36.0;
const WEBCAM_SIZE: f64 = 224.0;

#[derive(Debug, Clone, Serialize)]
pub struct CaptureSourceInfo {
    pub id: String,
    pub label: String,
    pub width: u32,
    pub height: u32,
    pub is_primary: bool,
}

fn native_window_handle(win: &WebviewWindow) -> Result<isize, String> {
    #[cfg(windows)]
    {
        Ok(win.hwnd().map_err(|e| e.to_string())?.0 as isize)
    }
    #[cfg(target_os = "macos")]
    {
        Ok(win.ns_window().map_err(|e| e.to_string())? as isize)
    }
}

fn monitor_logical_bounds(app: &tauri::AppHandle) -> Option<(f64, f64, f64, f64)> {
    let m = app.primary_monitor().ok().flatten()?;
    let scale = m.scale_factor();
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let pos = m.position();
    let size = m.size();
    Some((
        f64::from(pos.x) / scale,
        f64::from(pos.y) / scale,
        f64::from(size.width) / scale,
        f64::from(size.height) / scale,
    ))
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
    let y = my + (mh - h - HUD_H - HUD_BOTTOM_MARGIN - 20.0).max(48.0);
    Some((x, y))
}

fn exclude_window_from_capture(win: &WebviewWindow) -> Result<(), String> {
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

fn open_webcam_window(app: &tauri::AppHandle) -> Result<(), String> {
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

fn close_floating_window(app: &tauri::AppHandle, label: &str) {
    if let Some(win) = app.get_webview_window(label) {
        let _ = win.close();
    }
}

#[tauri::command]
pub(crate) fn capture_list_sources(
    app: tauri::AppHandle,
) -> Result<Vec<CaptureSourceInfo>, String> {
    let primary_name = app
        .primary_monitor()
        .ok()
        .flatten()
        .and_then(|m| m.name().cloned());
    let mut sources = Vec::new();
    if let Ok(monitors) = app.available_monitors() {
        for (idx, m) in monitors.into_iter().enumerate() {
            let name = m.name().cloned();
            let is_primary = match (&primary_name, &name) {
                (Some(p), Some(n)) => p == n,
                _ => idx == 0,
            };
            let label = name.unwrap_or_else(|| format!("Display {}", idx + 1));
            let size = m.size();
            sources.push(CaptureSourceInfo {
                id: format!("display-{idx}"),
                label,
                width: size.width,
                height: size.height,
                is_primary,
            });
        }
    }
    if sources.is_empty() {
        sources.push(CaptureSourceInfo {
            id: "display-0".into(),
            label: "Primary Display".into(),
            width: 1920,
            height: 1080,
            is_primary: true,
        });
    }
    Ok(sources)
}

#[tauri::command]
pub(crate) async fn hud_set_webcam(app: tauri::AppHandle, open: bool) -> Result<bool, String> {
    if open {
        open_webcam_window(&app)?;
        Ok(true)
    } else {
        close_floating_window(&app, WEBCAM_LABEL);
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

    if let Some(main) = app.get_webview_window("main") {
        let _ = main.hide();
    }

    if let Some(win) = app.get_webview_window(HUD_LABEL) {
        let _ = win.show();
        let _ = win.set_focus();
    } else {
        let mut builder = WebviewWindowBuilder::new(
            &app,
            HUD_LABEL,
            WebviewUrl::App("index.html?mode=hud".into()),
        )
        .title("huanyu-lumen · Recording HUD")
        .inner_size(HUD_W, HUD_H)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .resizable(false)
        .skip_taskbar(true)
        .shadow(false)
        .visible(false);
        if let Some((x, y)) = compute_bottom_center_pos(&app, HUD_W, HUD_H, HUD_BOTTOM_MARGIN) {
            builder = builder.position(x, y);
        }
        let win = match builder.build() {
            Ok(w) => w,
            Err(e) => {
                restore_main_window(&app);
                return Err(e.to_string());
            }
        };
        if let Err(e) = exclude_window_from_capture(&win) {
            let _ = win.close();
            restore_main_window(&app);
            return Err(e);
        }
        if let Some((x, y)) = compute_bottom_center_pos(&app, HUD_W, HUD_H, HUD_BOTTOM_MARGIN) {
            let _ = win.set_position(LogicalPosition::new(x, y));
        }
        if let Err(e) = win.show() {
            let _ = win.close();
            restore_main_window(&app);
            return Err(e.to_string());
        }
    }

    if default_camera && let Err(e) = open_webcam_window(&app) {
        eprintln!("[lumen-hud] webcam bubble open skipped: {e}");
    }
    if auto_show_tp && app.get_webview_window(TELEPROMPTER_LABEL).is_none() {
        let _ = teleprompter_toggle(app.clone());
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn hud_close(
    app: tauri::AppHandle,
    show_main: bool,
    navigate_home: Option<bool>,
) -> Result<(), String> {
    close_floating_window(&app, HUD_LABEL);
    close_floating_window(&app, WEBCAM_LABEL);
    if navigate_home.unwrap_or(false) {
        close_floating_window(&app, TELEPROMPTER_LABEL);
        let _ = app.emit("navigate_home", serde_json::json!({}));
    }
    if show_main {
        restore_main_window(&app);
    }
    Ok(())
}

/// Closes recording overlays, brings `main` back, and notifies it to open the
/// newly finalized `.lumenproj` in the editor paused at `00:00.00`.
pub(crate) fn finish_recording_to_editor(app: &tauri::AppHandle, project_dir: &str) {
    close_floating_window(app, HUD_LABEL);
    close_floating_window(app, WEBCAM_LABEL);
    close_floating_window(app, TELEPROMPTER_LABEL);
    restore_main_window(app);
    let _ = app.emit(
        "project_opened",
        serde_json::json!({ "project_dir": project_dir }),
    );
}
