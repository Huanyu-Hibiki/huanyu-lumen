//! macOS Accessibility point probe (`AxProbe`, M3-2 slice ④ / E2 ADR-0006):
//! enforces mandatory `element_rect ∩ window_bounds` clipping (Terminal
//! `AXTextArea` scrollback pitfall), per-PID one-time `AXManualAccessibility`,
//! and `AXSecureTextField` password redaction.

#![cfg(target_os = "macos")]

use std::cell::RefCell;
use std::collections::HashSet;
use std::ffi::{CStr, c_char};

use crate::CaptureError;
use crate::classify::{ElementInfo, RectPx};
use crate::mac_display_map::{
    LogicalRect, MainScale, anchor_scale, logical_rect_to_global_px, physical_point_to_logical,
    physical_rect_to_logical,
};
use crate::mac_mouse::{active_displays, primary_display_metrics};

#[repr(C)]
struct LumenMacAxResult {
    ok: i32,
    is_password: i32,
    pid: u32,
    depth: u8,
    has_rect: u8,
    has_parent_rect: u8,
    _pad: u8,
    elem_x: f64,
    elem_y: f64,
    elem_w: f64,
    elem_h: f64,
    parent_x: f64,
    parent_y: f64,
    parent_w: f64,
    parent_h: f64,
    name: [c_char; 256],
    role: [c_char; 64],
    role_name: [c_char; 64],
    identifier: [c_char; 128],
    query_us: u64,
}

unsafe extern "C" {
    fn lumen_mac_ax_is_trusted() -> i32;
    fn lumen_mac_ax_enable_manual_a11y(pid: u32);
    fn lumen_mac_ax_probe_point(
        lx: f64,
        ly: f64,
        win_x: f64,
        win_y: f64,
        win_w: f64,
        win_h: f64,
        out: *mut LumenMacAxResult,
    ) -> i32;
    fn lumen_mac_window_under_point(
        lx: f64,
        ly: f64,
        out_pid: *mut u32,
        out_x: *mut f64,
        out_y: *mut f64,
        out_w: *mut f64,
        out_h: *mut f64,
        name_buf: *mut c_char,
        name_cap: usize,
    ) -> i32;
}

/// Pure rectangle intersection clipping an element to its enclosing window bounds.
pub fn clip_rect_to_window(elem: RectPx, window: RectPx) -> Option<RectPx> {
    let left = elem.left.max(window.left);
    let top = elem.top.max(window.top);
    let right = elem.right.min(window.right);
    let bottom = elem.bottom.min(window.bottom);
    (right > left && bottom > top).then_some(RectPx {
        left,
        top,
        right,
        bottom,
    })
}

pub fn ax_is_trusted() -> bool {
    unsafe { lumen_mac_ax_is_trusted() != 0 }
}

fn c_buf_to_string(buf: &[c_char]) -> String {
    unsafe { CStr::from_ptr(buf.as_ptr()) }
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
fn logical_rect_to_px(x: f64, y: f64, w: f64, h: f64, sx: f64, sy: f64) -> RectPx {
    RectPx {
        left: (x * sx).round() as i32,
        top: (y * sy).round() as i32,
        right: ((x + w) * sx).round() as i32,
        bottom: ((y + h) * sy).round() as i32,
    }
}

pub fn window_under_point(px: i32, py: i32) -> Option<(String, RectPx, u32)> {
    let metrics = primary_display_metrics().ok()?;
    let displays = active_displays();
    let anchor = anchor_scale(
        &displays,
        MainScale {
            sx: metrics.scale_x,
            sy: metrics.scale_y,
        },
    );
    let (lx, ly) = physical_point_to_logical(px, py, &displays, anchor);
    let (mut pid, mut x, mut y, mut w, mut h) = (0_u32, 0.0, 0.0, 0.0, 0.0);
    let mut name_buf = [0 as c_char; 256];
    let ok = unsafe {
        lumen_mac_window_under_point(
            lx,
            ly,
            &mut pid,
            &mut x,
            &mut y,
            &mut w,
            &mut h,
            name_buf.as_mut_ptr(),
            name_buf.len(),
        )
    };
    if ok == 0 {
        return None;
    }
    Some((
        c_buf_to_string(&name_buf),
        logical_rect_to_global_px(LogicalRect { x, y, w, h }, &displays, anchor),
        pid,
    ))
}

/// Raw macOS Accessibility element reader backed by `ApplicationServices`.
/// Why an AX point query did not yield an element (mirrors the bridge's return code).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AxProbeFailure {
    NoElement,
    /// `kAXErrorAPIDisabled` (-25211): Accessibility permission missing or revoked.
    ApiDisabled,
    /// `kAXErrorCannotComplete` (-25204): the target app is hung.
    AppUnresponsive,
    Other(i32),
}

impl AxProbeFailure {
    pub fn describe(self) -> &'static str {
        match self {
            AxProbeFailure::NoElement => "no AX element at point",
            AxProbeFailure::ApiDisabled => "accessibility API disabled (-25211)",
            AxProbeFailure::AppUnresponsive => "AX target not responding (-25204)",
            AxProbeFailure::Other(_) => "AX point query failed",
        }
    }
}

/// `rc` from `lumen_mac_ax_probe_point`: 1 = hit, 0 = miss, negative = `AXError`.
pub fn classify_ax_probe_status(rc: i32) -> Option<AxProbeFailure> {
    match rc {
        1 => None,
        0 => Some(AxProbeFailure::NoElement),
        -25211 => Some(AxProbeFailure::ApiDisabled),
        -25204 => Some(AxProbeFailure::AppUnresponsive),
        other => Some(AxProbeFailure::Other(other)),
    }
}

pub struct AxProbe {
    scale_x: f64,
    scale_y: f64,
    manual_a11y_pids: RefCell<HashSet<u32>>,
    last_parent_rect: RefCell<Option<RectPx>>,
}

impl AxProbe {
    pub fn new() -> Result<Self, CaptureError> {
        let metrics = primary_display_metrics()?;
        Ok(Self {
            scale_x: metrics.scale_x,
            scale_y: metrics.scale_y,
            manual_a11y_pids: RefCell::new(HashSet::new()),
            last_parent_rect: RefCell::new(None),
        })
    }

    pub fn enable_manual_a11y_for_pid(&self, pid: u32) {
        if pid != 0 && self.manual_a11y_pids.borrow_mut().insert(pid) {
            unsafe { lumen_mac_ax_enable_manual_a11y(pid) };
        }
    }

    pub fn probe_point_in_window(
        &self,
        px: i32,
        py: i32,
        window_rect_px: RectPx,
    ) -> Result<ElementInfo, CaptureError> {
        *self.last_parent_rect.borrow_mut() = None;
        if !ax_is_trusted() {
            return Err(CaptureError::Os("accessibility not trusted".into()));
        }
        let displays = active_displays();
        let anchor = anchor_scale(
            &displays,
            MainScale {
                sx: self.scale_x,
                sy: self.scale_y,
            },
        );
        let (lx, ly) = physical_point_to_logical(px, py, &displays, anchor);
        let (wx, wy, ww, wh) = physical_rect_to_logical(window_rect_px, &displays, anchor);

        let mut raw = std::mem::MaybeUninit::<LumenMacAxResult>::zeroed();
        let rc = unsafe { lumen_mac_ax_probe_point(lx, ly, wx, wy, ww, wh, raw.as_mut_ptr()) };
        if let Some(failure) = classify_ax_probe_status(rc) {
            return Err(CaptureError::Os(failure.describe().into()));
        }
        let res = unsafe { raw.assume_init() };
        self.enable_manual_a11y_for_pid(res.pid);
        let elem_rect = (res.has_rect != 0)
            .then(|| {
                logical_rect_to_global_px(
                    LogicalRect {
                        x: res.elem_x,
                        y: res.elem_y,
                        w: res.elem_w,
                        h: res.elem_h,
                    },
                    &displays,
                    anchor,
                )
            })
            .and_then(|r| clip_rect_to_window(r, window_rect_px));
        let parent_rect = (res.has_parent_rect != 0)
            .then(|| {
                logical_rect_to_global_px(
                    LogicalRect {
                        x: res.parent_x,
                        y: res.parent_y,
                        w: res.parent_w,
                        h: res.parent_h,
                    },
                    &displays,
                    anchor,
                )
            })
            .and_then(|r| clip_rect_to_window(r, window_rect_px));
        *self.last_parent_rect.borrow_mut() = parent_rect;

        let is_password = res.is_password != 0;
        Ok(ElementInfo {
            name: if is_password {
                String::new()
            } else {
                c_buf_to_string(&res.name)
            },
            is_password,
            control_type: 0,
            control_type_name: c_buf_to_string(&res.role_name),
            class_name: c_buf_to_string(&res.role),
            automation_id: if is_password {
                String::new()
            } else {
                c_buf_to_string(&res.identifier)
            },
            framework_id: "macOS-AX".into(),
            depth: res.depth,
            pid: res.pid,
            rect: elem_rect,
            query_us: res.query_us,
        })
    }

    pub fn parent_rect(&self, _px: i32, _py: i32) -> Result<Option<RectPx>, CaptureError> {
        Ok(*self.last_parent_rect.borrow())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classify::sane_bounds;

    #[test]
    fn ax_probe_status_codes_are_told_apart() {
        assert_eq!(classify_ax_probe_status(1), None);
        assert_eq!(classify_ax_probe_status(0), Some(AxProbeFailure::NoElement));
        assert_eq!(
            classify_ax_probe_status(-25211),
            Some(AxProbeFailure::ApiDisabled)
        );
        assert_eq!(
            classify_ax_probe_status(-25204),
            Some(AxProbeFailure::AppUnresponsive)
        );
        assert_eq!(
            classify_ax_probe_status(-25202),
            Some(AxProbeFailure::Other(-25202))
        );
        assert!(AxProbeFailure::ApiDisabled.describe().contains("-25211"));
    }

    #[test]
    fn clip_rect_to_window_tames_oversized_scrollback_bounds() {
        let win = RectPx {
            left: 100,
            top: 80,
            right: 900,
            bottom: 680,
        };
        let scrollback = RectPx {
            left: 100,
            top: -12_000,
            right: 900,
            bottom: 24_000,
        };
        let clipped = clip_rect_to_window(scrollback, win).expect("intersects window");
        assert_eq!(clipped, win);
        assert!(sane_bounds(&clipped, 400, 300, 2940 * 1912));
    }

    #[test]
    fn clip_rect_to_window_rejects_disjoint_rects() {
        let win = RectPx {
            left: 0,
            top: 0,
            right: 400,
            bottom: 300,
        };
        let outside = RectPx {
            left: 500,
            top: 400,
            right: 700,
            bottom: 600,
        };
        assert_eq!(clip_rect_to_window(outside, win), None);
    }

    #[test]
    fn logical_rect_to_px_scales_retina_coordinates_cleanly() {
        let r = logical_rect_to_px(10.5, 20.0, 100.0, 44.5, 2.0, 2.0);
        assert_eq!(
            r,
            RectPx {
                left: 21,
                top: 40,
                right: 221,
                bottom: 129,
            }
        );
    }
}
