//! macOS shareable display/window enumeration and target coordinate mapping.

#![cfg(target_os = "macos")]

use std::ffi::{CStr, c_char};

use crate::CaptureError;
use crate::mac_display_map::{
    LogicalDisplay, LogicalRect, MainScale, anchor_scale, physical_rect, whole,
};
use crate::mac_mouse::{
    active_displays, display_at_point, display_metrics, main_scale, primary_display_metrics,
};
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

/// Computes the physical-pixel `ScreenMap` matching `target` for cursor
/// telemetry (multi-display convention: see `mac_display_map`).
pub fn screen_map_for_target(target: &CaptureTarget) -> Result<ScreenMap, CaptureError> {
    let main = main_scale()?;
    let anchor = anchor_scale(&active_displays(), main);
    let primary = primary_display_metrics()?;
    let main_display = LogicalDisplay {
        x: 0.0,
        y: 0.0,
        w: f64::from(primary.map.width) / main.sx,
        h: f64::from(primary.map.height) / main.sy,
        sx: main.sx,
        sy: main.sy,
    };
    screen_map_with(
        target,
        anchor,
        main_display,
        &display_metrics,
        &display_at_point,
    )
}

/// Pure dispatch of a [`CaptureTarget`] onto displays obtained through
/// `display` (by id) and `display_at` (by Core Graphics point).
pub(crate) fn screen_map_with(
    target: &CaptureTarget,
    main: MainScale,
    main_display: LogicalDisplay,
    display: &dyn Fn(u32) -> Option<LogicalDisplay>,
    display_at: &dyn Fn(f64, f64) -> Option<LogicalDisplay>,
) -> Result<ScreenMap, CaptureError> {
    let rect = |x: f64, y: f64, w: f64, h: f64| LogicalRect { x, y, w, h };
    let unknown = |id: u32| CaptureError::Os(format!("display {id} is not active"));
    match target {
        CaptureTarget::PrimaryDisplay => Ok(physical_rect(whole(main_display), main_display, main)),
        CaptureTarget::Display { display_id } => {
            let d = display(*display_id).ok_or_else(|| unknown(*display_id))?;
            Ok(physical_rect(whole(d), d, main))
        }
        CaptureTarget::Window {
            bounds_logical: Some([x, y, w, h]),
            ..
        } => {
            let (x, y, w, h) = (f64::from(*x), f64::from(*y), f64::from(*w), f64::from(*h));
            // A window straddling displays is attributed to the one holding its centre.
            let d = display_at(x + w / 2.0, y + h / 2.0).unwrap_or(main_display);
            Ok(physical_rect(rect(x, y, w, h), d, main))
        }
        CaptureTarget::Window {
            bounds_logical: None,
            ..
        } => Ok(physical_rect(whole(main_display), main_display, main)),
        CaptureTarget::Region {
            display_id,
            x,
            y,
            width,
            height,
        } => {
            let d = display(*display_id).ok_or_else(|| unknown(*display_id))?;
            let r = rect(
                d.x + f64::from(*x),
                d.y + f64::from(*y),
                f64::from(*width),
                f64::from(*height),
            );
            Ok(physical_rect(r, d, main))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RETINA_MAIN: MainScale = MainScale { sx: 2.0, sy: 2.0 };
    const MAIN: LogicalDisplay = LogicalDisplay {
        x: 0.0,
        y: 0.0,
        w: 1470.0,
        h: 956.0,
        sx: 2.0,
        sy: 2.0,
    };
    const EXTERNAL: LogicalDisplay = LogicalDisplay {
        x: 1470.0,
        y: 0.0,
        w: 1920.0,
        h: 1080.0,
        sx: 1.0,
        sy: 1.0,
    };

    fn lookup(id: u32) -> Option<LogicalDisplay> {
        match id {
            1 => Some(MAIN),
            2 => Some(EXTERNAL),
            _ => None,
        }
    }

    fn at(_x: f64, _y: f64) -> Option<LogicalDisplay> {
        Some(EXTERNAL)
    }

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

    /// Red loop for the 2026-12-24 review: an external 1× display selected in
    /// the HUD used to be mapped onto the main Retina display's rectangle.
    #[test]
    fn external_display_target_maps_to_its_own_physical_rectangle() {
        let m = screen_map_with(
            &CaptureTarget::Display { display_id: 2 },
            RETINA_MAIN,
            MAIN,
            &lookup,
            &at,
        )
        .unwrap();
        assert_eq!(m, ScreenMap::new(2940, 0, 1920, 1080));
    }

    #[test]
    fn inactive_display_target_fails_fast_instead_of_falling_back_to_main() {
        let err = screen_map_with(
            &CaptureTarget::Display { display_id: 9 },
            RETINA_MAIN,
            MAIN,
            &lookup,
            &at,
        );
        assert!(matches!(err, Err(CaptureError::Os(msg)) if msg.contains("display 9")));
    }

    #[test]
    fn window_on_external_display_uses_that_display_scale() {
        // Window bounds are absolute CG logical coordinates; this one sits on the
        // external display (origin 1470): x = 1470·2 + (1570 − 1470)·1 = 3040.
        let m = screen_map_with(
            &CaptureTarget::Window {
                window_id: 7,
                bounds_logical: Some([1570, 100, 800, 600]),
            },
            RETINA_MAIN,
            MAIN,
            &lookup,
            &at,
        )
        .unwrap();
        assert_eq!(m, ScreenMap::new(3040, 100, 800, 600));
    }

    #[test]
    fn primary_and_fallbacks_keep_the_historical_mapping() {
        for t in [
            CaptureTarget::PrimaryDisplay,
            CaptureTarget::Window {
                window_id: 1,
                bounds_logical: None,
            },
        ] {
            assert_eq!(
                screen_map_with(&t, RETINA_MAIN, MAIN, &lookup, &at).unwrap(),
                ScreenMap::new(0, 0, 2940, 1912)
            );
        }
    }
}
