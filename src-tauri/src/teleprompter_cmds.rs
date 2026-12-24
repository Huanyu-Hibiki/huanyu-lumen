//! Frameless, always-on-top, capture-invisible floating teleprompter window
//! (M4 slice ③): protected by `WDA_EXCLUDEFROMCAPTURE` (Windows) or
//! `NSWindowSharingNone` (macOS) so it never appears in recorded screen video.

#![cfg(any(windows, target_os = "macos"))]

use serde::Serialize;
use tauri::{Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

pub const TELEPROMPTER_LABEL: &str = "teleprompter";

#[derive(Debug, Clone, Serialize)]
pub struct TeleprompterStatus {
    pub open: bool,
    pub capture_excluded: bool,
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

#[tauri::command]
pub(crate) fn teleprompter_status(app: tauri::AppHandle) -> Result<TeleprompterStatus, String> {
    let Some(win) = app.get_webview_window(TELEPROMPTER_LABEL) else {
        return Ok(TeleprompterStatus {
            open: false,
            capture_excluded: false,
        });
    };
    let handle = native_window_handle(&win)?;
    let capture_excluded = lumen_capture::is_window_capture_excluded(handle).unwrap_or(false);
    Ok(TeleprompterStatus {
        open: true,
        capture_excluded,
    })
}

#[tauri::command]
pub(crate) fn teleprompter_toggle(app: tauri::AppHandle) -> Result<TeleprompterStatus, String> {
    use tauri::Emitter as _;
    if let Some(win) = app.get_webview_window(TELEPROMPTER_LABEL) {
        let _ = win.close();
        let _ = app.emit("teleprompter_closed", serde_json::json!({}));
        return Ok(TeleprompterStatus {
            open: false,
            capture_excluded: false,
        });
    }
    let win = WebviewWindowBuilder::new(
        &app,
        TELEPROMPTER_LABEL,
        WebviewUrl::App("index.html?mode=teleprompter".into()),
    )
    .title("huanyu-lumen · Teleprompter")
    .inner_size(560.0, 260.0)
    .min_inner_size(320.0, 160.0)
    .decorations(false)
    .transparent(true)
    .always_on_top(true)
    .skip_taskbar(true)
    .visible(false)
    .build()
    .map_err(|e| e.to_string())?;
    let handle = match native_window_handle(&win) {
        Ok(h) => h,
        Err(e) => {
            let _ = win.close();
            return Err(e);
        }
    };
    if let Err(e) = lumen_capture::set_window_capture_excluded(handle, true) {
        let _ = win.close();
        return Err(e.to_string());
    }
    let capture_excluded = lumen_capture::is_window_capture_excluded(handle).unwrap_or(false);
    win.show().map_err(|e| e.to_string())?;
    Ok(TeleprompterStatus {
        open: true,
        capture_excluded,
    })
}

#[tauri::command]
pub(crate) fn teleprompter_close(app: tauri::AppHandle) -> Result<(), String> {
    use tauri::Emitter as _;
    if let Some(win) = app.get_webview_window(TELEPROMPTER_LABEL) {
        let _ = win.close();
    }
    let _ = app.emit("teleprompter_closed", serde_json::json!({}));
    Ok(())
}
