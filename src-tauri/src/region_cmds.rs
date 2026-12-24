//! Fullscreen transparent optical region/window selector overlay window.

#![cfg(any(windows, target_os = "macos"))]

use tauri::{Emitter, LogicalPosition, Manager, WebviewUrl, WebviewWindowBuilder};

use crate::hud_cmds::{
    HUD_LABEL, WEBCAM_LABEL, close_floating_window, exclude_window_from_capture,
    monitor_logical_bounds, resize_hud_anchored_bottom,
};

pub const REGION_LABEL: &str = "region-selector";

fn restore_recording_overlays(app: &tauri::AppHandle) {
    if let Some(hud) = app.get_webview_window(HUD_LABEL) {
        resize_hud_anchored_bottom(app, false);
        let _ = hud.show();
        let _ = hud.set_focus();
    }
    if let Some(cam) = app.get_webview_window(WEBCAM_LABEL) {
        let _ = cam.show();
    }
}

#[tauri::command]
pub(crate) async fn region_selector_open(app: tauri::AppHandle) -> Result<(), String> {
    if let Some(existing) = app.get_webview_window(REGION_LABEL) {
        let _ = existing.show();
        let _ = existing.set_focus();
        return Ok(());
    }
    if let Some(hud) = app.get_webview_window(HUD_LABEL) {
        let _ = hud.hide();
    }
    if let Some(cam) = app.get_webview_window(WEBCAM_LABEL) {
        let _ = cam.hide();
    }
    let (mx, my, mw, mh) = monitor_logical_bounds(&app).unwrap_or((0.0, 0.0, 1470.0, 956.0));
    let win = match WebviewWindowBuilder::new(
        &app,
        REGION_LABEL,
        WebviewUrl::App("index.html?mode=region".into()),
    )
    .title("huanyu-lumen · Select Capture Region")
    .position(mx, my)
    .inner_size(mw, mh)
    .decorations(false)
    .transparent(true)
    .always_on_top(true)
    .resizable(false)
    .skip_taskbar(true)
    .shadow(false)
    .visible(false)
    .build()
    {
        Ok(w) => w,
        Err(e) => {
            restore_recording_overlays(&app);
            return Err(e.to_string());
        }
    };
    if let Err(e) = exclude_window_from_capture(&win) {
        let _ = win.close();
        restore_recording_overlays(&app);
        return Err(e);
    }
    let _ = win.set_position(LogicalPosition::new(mx, my));
    if let Err(e) = win.show() {
        let _ = win.close();
        restore_recording_overlays(&app);
        return Err(e.to_string());
    }
    let _ = win.set_focus();
    Ok(())
}

#[tauri::command]
pub(crate) async fn region_selector_confirm(
    app: tauri::AppHandle,
    payload: serde_json::Value,
) -> Result<(), String> {
    close_floating_window(&app, REGION_LABEL);
    restore_recording_overlays(&app);
    let _ = app.emit_to(HUD_LABEL, "hud_source_selected", payload);
    Ok(())
}

#[tauri::command]
pub(crate) async fn region_selector_cancel(app: tauri::AppHandle) -> Result<(), String> {
    close_floating_window(&app, REGION_LABEL);
    restore_recording_overlays(&app);
    Ok(())
}
