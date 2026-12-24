//! Per-display fullscreen transparent optical region/window selector overlays.

#![cfg(any(windows, target_os = "macos"))]

use lumen_capture::CaptureDisplayInfo;
use tauri::{
    Emitter, LogicalPosition, Manager, PhysicalPosition, PhysicalSize, WebviewUrl,
    WebviewWindowBuilder,
};

use crate::hud_cmds::{
    HUD_LABEL, WEBCAM_LABEL, exclude_window_from_capture, resize_hud_anchored_bottom,
    tauri_fallback_displays,
};
use crate::main_thread::{MAIN_THREAD_TIMEOUT, run_on_main_with_timeout};

pub const REGION_LABEL: &str = "region-selector";

/// Closes every active per-display region selector overlay window.
pub(crate) fn close_all_region_windows(app: &tauri::AppHandle) {
    let labels: Vec<String> = app
        .webview_windows()
        .into_keys()
        .filter(|l| l == REGION_LABEL || l.starts_with("region-selector-"))
        .collect();
    for label in labels {
        if let Some(win) = app.get_webview_window(&label) {
            let _ = win.close();
        }
    }
}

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

async fn resolve_displays(app: &tauri::AppHandle) -> Vec<CaptureDisplayInfo> {
    if let Ok(cat) = tauri::async_runtime::spawn_blocking(|| {
        lumen_capture::list_capture_sources(std::process::id())
    })
    .await
        && !cat.displays.is_empty()
    {
        return cat.displays;
    }
    tauri_fallback_displays(app)
}

#[tauri::command]
pub(crate) async fn region_selector_open(app: tauri::AppHandle) -> Result<(), String> {
    let displays = resolve_displays(&app).await;
    let app_clone = app.clone();
    run_on_main_with_timeout(&app, MAIN_THREAD_TIMEOUT, move || {
        let existing: Vec<String> = app_clone
            .webview_windows()
            .into_keys()
            .filter(|l| l == REGION_LABEL || l.starts_with("region-selector-"))
            .collect();
        if !existing.is_empty() {
            for label in existing {
                if let Some(w) = app_clone.get_webview_window(&label) {
                    let _ = w.show();
                    let _ = w.set_focus();
                }
            }
            return Ok(());
        }
        if let Some(hud) = app_clone.get_webview_window(HUD_LABEL) {
            let _ = hud.hide();
        }
        if let Some(cam) = app_clone.get_webview_window(WEBCAM_LABEL) {
            let _ = cam.hide();
        }
        let targets: Vec<CaptureDisplayInfo> = if displays.is_empty() {
            vec![CaptureDisplayInfo {
                display_id: 1,
                label: "Display 1".into(),
                x: 0,
                y: 0,
                width: 1470,
                height: 956,
                scale_factor: 2.0,
                is_primary: true,
                phys_x: None,
                phys_y: None,
                phys_width: None,
                phys_height: None,
            }]
        } else {
            displays
        };
        let mut opened = Vec::with_capacity(targets.len());
        for (idx, d) in targets.iter().enumerate() {
            let label = format!("{REGION_LABEL}-{idx}");
            let url = format!(
                "index.html?mode=region&display_id={}&ox={}&oy={}&dw={}&dh={}",
                d.display_id, d.x, d.y, d.width, d.height
            );
            let win =
                match WebviewWindowBuilder::new(&app_clone, &label, WebviewUrl::App(url.into()))
                    .title("huanyu-lumen · Select Capture Region")
                    .position(f64::from(d.x), f64::from(d.y))
                    .inner_size(f64::from(d.width.max(64)), f64::from(d.height.max(64)))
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
                        close_all_region_windows(&app_clone);
                        restore_recording_overlays(&app_clone);
                        return Err(e.to_string());
                    }
                };
            if let Err(e) = exclude_window_from_capture(&win) {
                let _ = win.close();
                close_all_region_windows(&app_clone);
                restore_recording_overlays(&app_clone);
                return Err(e);
            }
            if let (Some(px), Some(py), Some(pw), Some(ph)) =
                (d.phys_x, d.phys_y, d.phys_width, d.phys_height)
            {
                let _ = win.set_position(PhysicalPosition::new(px, py));
                let _ = win.set_size(PhysicalSize::new(pw.max(64), ph.max(64)));
            } else {
                let _ = win.set_position(LogicalPosition::new(f64::from(d.x), f64::from(d.y)));
            }
            if let Err(e) = win.show() {
                let _ = win.close();
                close_all_region_windows(&app_clone);
                restore_recording_overlays(&app_clone);
                return Err(e.to_string());
            }
            opened.push(win);
        }
        if let Some(first) = opened.first() {
            let _ = first.set_focus();
        }
        Ok(())
    })
}

#[tauri::command]
pub(crate) async fn region_selector_confirm(
    app: tauri::AppHandle,
    payload: serde_json::Value,
) -> Result<(), String> {
    close_all_region_windows(&app);
    restore_recording_overlays(&app);
    let _ = app.emit_to(HUD_LABEL, "hud_source_selected", payload);
    Ok(())
}

#[tauri::command]
pub(crate) async fn region_selector_cancel(app: tauri::AppHandle) -> Result<(), String> {
    close_all_region_windows(&app);
    restore_recording_overlays(&app);
    Ok(())
}
