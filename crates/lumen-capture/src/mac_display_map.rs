//! Multi-display coordinate mapping for cursor telemetry and AX probing (macOS).
//!
//! Both the NSEvent tracker (`mac_mouse_bridge.m::lumen_global_physical`) and
//! [`crate::mac_sck_sources::screen_map_for_target`] agree on one global
//! *physical-pixel* space, otherwise `u/v` normalisation and semantic zoom land
//! on the wrong control whenever a Retina built-in display is combined with a
//! 1× external one.
//!
//! Convention (Core Graphics logical space: origin at the main display's
//! top-left, y growing downwards):
//!
//! * every display is **anchored** at `logical origin × anchor scale` where
//!   `anchor scale = max(main scale, max active display scale)`;
//! * every display is **sized** with its **own** backing scale.
//!
//! Using the maximum active scale guarantees displays never overlap even when
//! a 1× external display is primary with a 2× Retina display to its left/above.
//! When the main display has the max scale (e.g. 2× Retina main + 1× external),
//! this collapses identically to `logical origin × main scale`.

use crate::classify::RectPx;
use crate::telemetry::ScreenMap;

/// A display in Core Graphics logical coordinates (origin at its top-left,
/// y growing downwards) together with its backing scale factor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LogicalDisplay {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub sx: f64,
    pub sy: f64,
}

/// A logical rectangle (a whole display or a sub-rectangle of one).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LogicalRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Anchor scale factor used to separate display origins in global physical space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MainScale {
    pub sx: f64,
    pub sy: f64,
}

/// Returns the component-wise maximum backing scale across all active displays,
/// floored by `fallback` (ensures non-overlapping global physical regions).
pub fn anchor_scale(displays: &[LogicalDisplay], fallback: MainScale) -> MainScale {
    let mut sx = if fallback.sx > 0.1 { fallback.sx } else { 1.0 };
    let mut sy = if fallback.sy > 0.1 { fallback.sy } else { 1.0 };
    for d in displays {
        if d.sx > sx {
            sx = d.sx;
        }
        if d.sy > sy {
            sy = d.sy;
        }
    }
    MainScale { sx, sy }
}

/// Maps a logical rectangle that lives on `display` into the shared global
/// physical-pixel space.
pub fn physical_rect(rect: LogicalRect, display: LogicalDisplay, anchor: MainScale) -> ScreenMap {
    ScreenMap::new(
        (display.x * anchor.sx + (rect.x - display.x) * display.sx).round() as i32,
        (display.y * anchor.sy + (rect.y - display.y) * display.sy).round() as i32,
        (rect.w * display.sx).round().max(1.0) as i32,
        (rect.h * display.sy).round().max(1.0) as i32,
    )
}

/// Convenience: the rectangle of a whole display.
pub fn whole(display: LogicalDisplay) -> LogicalRect {
    LogicalRect {
        x: display.x,
        y: display.y,
        w: display.w,
        h: display.h,
    }
}

/// Inverts a global physical-pixel point back into Core Graphics logical coords.
pub fn physical_point_to_logical(
    px: i32,
    py: i32,
    displays: &[LogicalDisplay],
    anchor: MainScale,
) -> (f64, f64) {
    for d in displays {
        let r = physical_rect(whole(*d), *d, anchor);
        if px >= r.x && px < r.x + r.width && py >= r.y && py < r.y + r.height {
            return (
                d.x + f64::from(px - r.x) / d.sx.max(0.1),
                d.y + f64::from(py - r.y) / d.sy.max(0.1),
            );
        }
    }
    (
        f64::from(px) / anchor.sx.max(0.1),
        f64::from(py) / anchor.sy.max(0.1),
    )
}

/// Maps a Core Graphics logical rectangle into the shared global physical `RectPx`,
/// attributed to the active display containing its centre.
pub fn logical_rect_to_global_px(
    rect: LogicalRect,
    displays: &[LogicalDisplay],
    anchor: MainScale,
) -> RectPx {
    let cx = rect.x + rect.w * 0.5;
    let cy = rect.y + rect.h * 0.5;
    if let Some(d) = displays
        .iter()
        .find(|d| cx >= d.x && cx < d.x + d.w && cy >= d.y && cy < d.y + d.h)
    {
        let m = physical_rect(rect, *d, anchor);
        return RectPx {
            left: m.x,
            top: m.y,
            right: m.x + m.width,
            bottom: m.y + m.height,
        };
    }
    RectPx {
        left: (rect.x * anchor.sx).round() as i32,
        top: (rect.y * anchor.sy).round() as i32,
        right: ((rect.x + rect.w) * anchor.sx).round() as i32,
        bottom: ((rect.y + rect.h) * anchor.sy).round() as i32,
    }
}

/// Inverts a global physical `RectPx` back into Core Graphics logical `(x, y, w, h)`
/// using the active display containing the rectangle's physical centre.
pub fn physical_rect_to_logical(
    rect: RectPx,
    displays: &[LogicalDisplay],
    anchor: MainScale,
) -> (f64, f64, f64, f64) {
    let cx = (rect.left + rect.right) / 2;
    let cy = (rect.top + rect.bottom) / 2;
    for d in displays {
        let r = physical_rect(whole(*d), *d, anchor);
        if cx >= r.x && cx < r.x + r.width && cy >= r.y && cy < r.y + r.height {
            let sx = d.sx.max(0.1);
            let sy = d.sy.max(0.1);
            return (
                d.x + f64::from(rect.left - r.x) / sx,
                d.y + f64::from(rect.top - r.y) / sy,
                f64::from(rect.width()) / sx,
                f64::from(rect.height()) / sy,
            );
        }
    }
    let sx = anchor.sx.max(0.1);
    let sy = anchor.sy.max(0.1);
    (
        f64::from(rect.left) / sx,
        f64::from(rect.top) / sy,
        f64::from(rect.width()) / sx,
        f64::from(rect.height()) / sy,
    )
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
    const EXTERNAL_RIGHT: LogicalDisplay = LogicalDisplay {
        x: 1470.0,
        y: 0.0,
        w: 1920.0,
        h: 1080.0,
        sx: 1.0,
        sy: 1.0,
    };
    // Matches the live dual-screen topology: 2× built-in + 1× Mi Monitor above/left.
    const MI_MONITOR: LogicalDisplay = LogicalDisplay {
        x: -532.0,
        y: -1440.0,
        w: 2560.0,
        h: 1440.0,
        sx: 1.0,
        sy: 1.0,
    };

    #[test]
    fn single_retina_display_keeps_the_historical_mapping() {
        assert_eq!(
            ScreenMap::new(0, 0, 2940, 1912),
            physical_rect(whole(MAIN), MAIN, RETINA_MAIN)
        );
    }

    #[test]
    fn external_1x_display_right_of_retina_main_is_sized_with_its_own_scale() {
        assert_eq!(
            ScreenMap::new(2940, 0, 1920, 1080),
            physical_rect(whole(EXTERNAL_RIGHT), EXTERNAL_RIGHT, RETINA_MAIN)
        );
    }

    #[test]
    fn inverted_dpi_layout_uses_max_active_scale_without_overlap() {
        let ext_primary = LogicalDisplay {
            x: 0.0,
            y: 0.0,
            w: 1920.0,
            h: 1080.0,
            sx: 1.0,
            sy: 1.0,
        };
        let retina_left = LogicalDisplay {
            x: -1470.0,
            y: 0.0,
            w: 1470.0,
            h: 956.0,
            sx: 2.0,
            sy: 2.0,
        };
        let all = [ext_primary, retina_left];
        let anchor = anchor_scale(&all, MainScale { sx: 1.0, sy: 1.0 });
        assert_eq!(anchor, MainScale { sx: 2.0, sy: 2.0 });
        let r_ext = physical_rect(whole(ext_primary), ext_primary, anchor);
        let r_ret = physical_rect(whole(retina_left), retina_left, anchor);
        assert!(
            r_ret.x + r_ret.width <= r_ext.x,
            "displays must not overlap"
        );
        assert_eq!(
            physical_point_to_logical(r_ret.x + 200, r_ret.y + 100, &all, anchor),
            (-1370.0, 50.0)
        );
        assert_eq!(
            physical_point_to_logical(r_ext.x + 200, r_ext.y + 100, &all, anchor),
            (200.0, 100.0)
        );
    }

    #[test]
    fn real_mi_monitor_geometry_round_trips_points_and_rects() {
        let all = [MAIN, MI_MONITOR];
        let anchor = anchor_scale(&all, RETINA_MAIN);
        let mi_map = physical_rect(whole(MI_MONITOR), MI_MONITOR, anchor);
        assert_eq!(mi_map, ScreenMap::new(-1064, -2880, 2560, 1440));
        // Center of Mi Monitor: CG (748, -720) -> physical (216, -2160) -> (u=0.5, v=0.5).
        let (lx, ly) = physical_point_to_logical(
            mi_map.x + mi_map.width / 2,
            mi_map.y + mi_map.height / 2,
            &all,
            anchor,
        );
        assert!((lx - 748.0).abs() < 1e-6 && (ly - -720.0).abs() < 1e-6);
        assert_eq!(mi_map.normalize(216, -2160), (0.5, 0.5));

        let win = LogicalRect {
            x: -200.0,
            y: -1200.0,
            w: 1000.0,
            h: 700.0,
        };
        let px_rect = logical_rect_to_global_px(win, &all, anchor);
        assert_eq!(
            px_rect,
            RectPx {
                left: -1064 + 332,
                top: -2880 + 240,
                right: -1064 + 1332,
                bottom: -2880 + 940,
            }
        );
        let (rx, ry, rw, rh) = physical_rect_to_logical(px_rect, &all, anchor);
        assert!((rx - win.x).abs() < 1e-6);
        assert!((ry - win.y).abs() < 1e-6);
        assert!((rw - win.w).abs() < 1e-6);
        assert!((rh - win.h).abs() < 1e-6);
    }

    #[test]
    fn region_on_external_and_main_displays_match_display_scale() {
        let ext = LogicalRect {
            x: 1570.0,
            y: 50.0,
            w: 800.0,
            h: 600.0,
        };
        assert_eq!(
            ScreenMap::new(3040, 50, 800, 600),
            physical_rect(ext, EXTERNAL_RIGHT, RETINA_MAIN)
        );
        let main = LogicalRect {
            x: 100.0,
            y: 50.0,
            w: 800.0,
            h: 600.0,
        };
        assert_eq!(
            ScreenMap::new(200, 100, 1600, 1200),
            physical_rect(main, MAIN, RETINA_MAIN)
        );
    }
}
