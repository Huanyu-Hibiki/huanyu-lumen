//! macOS shareable display/window enumeration and target coordinate mapping.

#![cfg(target_os = "macos")]

use std::ffi::{CStr, c_char};

use crate::CaptureError;
use crate::mac_mouse::{primary_display_metrics, primary_monitor_map};
use crate::session_config::{CaptureSourceCatalog, CaptureTarget};
use crate::telemetry::ScreenMap;

unsafe extern "C" {
    fn lumen_mac_sck_list_sources(exclude_pid: u32) -> *mut c_char;
    fn lumen_mac_sck_free_str(ptr: *mut c_char);
}

/// Parses the JSON payload emitted by `lumen_mac_sck_list_sources`.
pub fn parse_source_catalog_json(raw: &str) -> CaptureSourceCatalog {
    serde_json::from_str(raw).unwrap_or_default()
}

/// Enumerates shareable displays and normal-layer on-screen windows on macOS.
pub fn list_capture_sources(exclude_pid: u32) -> CaptureSourceCatalog {
    let ptr = unsafe { lumen_mac_sck_list_sources(exclude_pid) };
    if ptr.is_null() {
        return CaptureSourceCatalog::default();
    }
    let catalog = {
        let s = unsafe { CStr::from_ptr(ptr) }.to_string_lossy();
        parse_source_catalog_json(&s)
    };
    unsafe { lumen_mac_sck_free_str(ptr) };
    catalog
}

/// Encodes [`CaptureTarget`] into flat FFI arguments for `lumen_mac_sck_start`.
pub(crate) fn pack_target_ffi(target: &CaptureTarget) -> (i32, u32, i32, i32, u32, u32) {
    match target {
        CaptureTarget::PrimaryDisplay => (0, 0, 0, 0, 0, 0),
        CaptureTarget::Display { display_id } => (1, *display_id, 0, 0, 0, 0),
        CaptureTarget::Window { window_id, .. } => (2, *window_id, 0, 0, 0, 0),
        CaptureTarget::Region {
            display_id,
            x,
            y,
            width,
            height,
        } => (3, *display_id, *x, *y, *width, *height),
    }
}

/// Computes the physical-pixel `ScreenMap` matching `target` for cursor telemetry.
pub(crate) fn screen_map_for_target(target: &CaptureTarget) -> Result<ScreenMap, CaptureError> {
    let metrics = primary_display_metrics()?;
    match target {
        CaptureTarget::Region {
            x,
            y,
            width,
            height,
            ..
        } => Ok(ScreenMap::new(
            metrics.map.x + ((*x as f64) * metrics.scale_x).round() as i32,
            metrics.map.y + ((*y as f64) * metrics.scale_y).round() as i32,
            ((*width as f64) * metrics.scale_x).round().max(1.0) as i32,
            ((*height as f64) * metrics.scale_y).round().max(1.0) as i32,
        )),
        CaptureTarget::Window {
            bounds_logical: Some([x, y, w, h]),
            ..
        } => Ok(ScreenMap::new(
            ((*x as f64) * metrics.scale_x).round() as i32,
            ((*y as f64) * metrics.scale_y).round() as i32,
            ((*w as f64) * metrics.scale_x).round().max(1.0) as i32,
            ((*h as f64) * metrics.scale_y).round().max(1.0) as i32,
        )),
        _ => primary_monitor_map(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_source_catalog_and_packs_targets() {
        let json = r#"{
            "displays":[{"display_id":1,"label":"Display 1","x":0,"y":0,"width":1470,"height":956,"scale_factor":2.0,"is_primary":true}],
            "windows":[{"window_id":42,"pid":100,"app_name":"Orca","title":"Docs","x":100,"y":80,"width":900,"height":600}]
        }"#;
        let cat = parse_source_catalog_json(json);
        assert_eq!(cat.displays.len(), 1);
        assert_eq!(cat.displays[0].display_id, 1);
        assert_eq!(cat.windows.len(), 1);
        assert_eq!(cat.windows[0].app_name, "Orca");

        assert_eq!(
            pack_target_ffi(&CaptureTarget::Region {
                display_id: 7,
                x: 10,
                y: 20,
                width: 800,
                height: 600
            }),
            (3, 7, 10, 20, 800, 600)
        );
        assert_eq!(
            pack_target_ffi(&CaptureTarget::Window {
                window_id: 99,
                bounds_logical: None
            }),
            (2, 99, 0, 0, 0, 0)
        );
    }
}
