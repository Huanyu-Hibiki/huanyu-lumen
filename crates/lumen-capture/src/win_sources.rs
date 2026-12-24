//! Windows display/window enumeration, [`CaptureTarget`] resolution for WGC,
//! and physical-pixel [`ScreenMap`] mapping for multi-monitor / window / region capture.

#![cfg(windows)]

use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;
use windows::core::BOOL;

use crate::CaptureError;
use crate::session_config::{CaptureDisplayInfo, CaptureSourceCatalog, CaptureTarget};
use crate::telemetry::ScreenMap;
#[cfg(test)]
use crate::win_windows::hwnd_from_window_id;
use crate::win_windows::{
    enumerate_shareable_windows, validate_capturable_window, window_phys_rect,
};

/// Physical-pixel crop rectangle within a captured WGC monitor surface.
/// Width and height are guaranteed even and `>= 2` for NV12 encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CropRect {
    pub(crate) x: u32,
    pub(crate) y: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

pub(crate) enum ResolvedWgcTarget {
    Monitor {
        hmonitor: HMONITOR,
        crop: Option<CropRect>,
    },
    Window {
        hwnd: HWND,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct WinMonitor {
    pub(crate) display_id: u32,
    pub(crate) hmonitor: HMONITOR,
    pub(crate) phys_left: i32,
    pub(crate) phys_top: i32,
    pub(crate) phys_width: i32,
    pub(crate) phys_height: i32,
    pub(crate) scale_factor: f64,
    pub(crate) label: String,
    pub(crate) is_primary: bool,
}

impl WinMonitor {
    pub(crate) fn logical_origin(&self) -> (i32, i32) {
        (
            (f64::from(self.phys_left) / self.scale_factor).round() as i32,
            (f64::from(self.phys_top) / self.scale_factor).round() as i32,
        )
    }

    fn to_display_info(&self) -> CaptureDisplayInfo {
        let (x, y) = self.logical_origin();
        CaptureDisplayInfo {
            display_id: self.display_id,
            label: self.label.clone(),
            x,
            y,
            width: (f64::from(self.phys_width) / self.scale_factor)
                .round()
                .max(1.0) as u32,
            height: (f64::from(self.phys_height) / self.scale_factor)
                .round()
                .max(1.0) as u32,
            scale_factor: self.scale_factor,
            is_primary: self.is_primary,
            phys_x: Some(self.phys_left),
            phys_y: Some(self.phys_top),
            phys_width: Some(self.phys_width.max(1) as u32),
            phys_height: Some(self.phys_height.max(1) as u32),
        }
    }

    pub(crate) fn phys_contains(&self, px: i64, py: i64) -> bool {
        let left = i64::from(self.phys_left);
        let top = i64::from(self.phys_top);
        px >= left
            && px < left + i64::from(self.phys_width)
            && py >= top
            && py < top + i64::from(self.phys_height)
    }
}

fn parse_device_display_id(device_name: &str) -> Option<u32> {
    let digits: String = device_name
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    digits.parse::<u32>().ok().filter(|&id| id > 0)
}

/// Allocates a unique positive display ID without colliding with existing entries
/// (even when displays have non-contiguous Windows IDs like `\\.\DISPLAY2`).
pub(crate) fn allocate_unique_display_id(existing_ids: &[u32], preferred: Option<u32>) -> u32 {
    if let Some(id) = preferred
        && id > 0
        && !existing_ids.contains(&id)
    {
        return id;
    }
    (1_u32..).find(|id| !existing_ids.contains(id)).unwrap_or(1)
}

unsafe extern "system" fn enum_monitors_proc(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let out = unsafe { &mut *(lparam.0 as *mut Vec<WinMonitor>) };
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if !unsafe { GetMonitorInfoW(hmonitor, &mut info.monitorInfo) }.as_bool() {
            return;
        }
        let rc = info.monitorInfo.rcMonitor;
        let phys_w = i64::from(rc.right)
            .saturating_sub(i64::from(rc.left))
            .clamp(1, i64::from(i32::MAX)) as i32;
        let phys_h = i64::from(rc.bottom)
            .saturating_sub(i64::from(rc.top))
            .clamp(1, i64::from(i32::MAX)) as i32;
        let mut dpi_x = 96_u32;
        let mut dpi_y = 96_u32;
        let scale_factor =
            if unsafe { GetDpiForMonitor(hmonitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) }
                .is_ok()
                && dpi_x >= 96
            {
                f64::from(dpi_x) / 96.0
            } else {
                1.0
            };
        let nul = info
            .szDevice
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(info.szDevice.len());
        let device = String::from_utf16_lossy(&info.szDevice[..nul]);
        let is_primary = (info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0;
        let existing_ids: Vec<u32> = out.iter().map(|m| m.display_id).collect();
        let display_id =
            allocate_unique_display_id(&existing_ids, parse_device_display_id(&device));
        let label = if device.is_empty() {
            format!("Display {display_id}")
        } else {
            device
        };
        out.push(WinMonitor {
            display_id,
            hmonitor,
            phys_left: rc.left,
            phys_top: rc.top,
            phys_width: phys_w,
            phys_height: phys_h,
            scale_factor,
            label,
            is_primary,
        });
    }));
    BOOL(1)
}

pub(crate) fn enumerate_monitors() -> Vec<WinMonitor> {
    let mut list = Vec::<WinMonitor>::new();
    let ptr = (&mut list as *mut Vec<WinMonitor>) as isize;
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(enum_monitors_proc), LPARAM(ptr));
    }
    list.sort_by(|a, b| {
        b.is_primary
            .cmp(&a.is_primary)
            .then_with(|| a.display_id.cmp(&b.display_id))
    });
    list
}

/// Enumerates shareable displays and visible top-level application windows on Windows.
pub fn list_capture_sources(exclude_pid: u32) -> CaptureSourceCatalog {
    let monitors = enumerate_monitors();
    let displays = monitors.iter().map(WinMonitor::to_display_info).collect();
    let windows = enumerate_shareable_windows(exclude_pid, &monitors);
    CaptureSourceCatalog { displays, windows }
}

/// Intersects a display-local logical region with `[0, mon_w] × [0, mon_h]` in
/// signed pixel space and rounds dimensions down to even `>= 2` for NV12.
pub(crate) fn compute_region_crop_phys(
    mon_w: u32,
    mon_h: u32,
    scale: f64,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> Result<CropRect, CaptureError> {
    if !scale.is_finite() || scale <= 0.0 || mon_w < 2 || mon_h < 2 {
        return Err(CaptureError::Os(
            "invalid monitor geometry for region".into(),
        ));
    }
    let rx0 = (f64::from(x) * scale).round();
    let ry0 = (f64::from(y) * scale).round();
    let rx1 = ((f64::from(x) + f64::from(width)) * scale).round();
    let ry1 = ((f64::from(y) + f64::from(height)) * scale).round();
    let ix0 = rx0.max(0.0);
    let iy0 = ry0.max(0.0);
    let ix1 = rx1.min(f64::from(mon_w));
    let iy1 = ry1.min(f64::from(mon_h));
    if ix1 - ix0 < 2.0 || iy1 - iy0 < 2.0 {
        return Err(CaptureError::Os(format!(
            "region {width}x{height} @ ({x},{y}) lies outside monitor {mon_w}x{mon_h} or is too small"
        )));
    }
    let x0 = ix0 as u32;
    let y0 = iy0 as u32;
    let cw = ((ix1 - ix0) as u32) & !1;
    let ch = ((iy1 - iy0) as u32) & !1;
    if cw < 2 || ch < 2 || x0 + cw > mon_w || y0 + ch > mon_h {
        return Err(CaptureError::Os(format!(
            "region {width}x{height} @ ({x},{y}) resolves to degenerate physical size {cw}x{ch}"
        )));
    }
    Ok(CropRect {
        x: x0,
        y: y0,
        width: cw,
        height: ch,
    })
}

fn find_monitor(monitors: &[WinMonitor], display_id: u32) -> Result<&WinMonitor, CaptureError> {
    monitors
        .iter()
        .find(|m| m.display_id == display_id)
        .ok_or_else(|| CaptureError::Os(format!("display {display_id} is not active")))
}

fn primary_monitor(monitors: &[WinMonitor]) -> Result<&WinMonitor, CaptureError> {
    monitors
        .iter()
        .find(|m| m.is_primary)
        .or_else(|| monitors.first())
        .ok_or_else(|| CaptureError::Os("no active displays found".into()))
}

pub(crate) fn resolve_wgc_target(
    target: &CaptureTarget,
) -> Result<ResolvedWgcTarget, CaptureError> {
    let monitors = enumerate_monitors();
    match target {
        CaptureTarget::PrimaryDisplay => {
            let m = primary_monitor(&monitors)?;
            Ok(ResolvedWgcTarget::Monitor {
                hmonitor: m.hmonitor,
                crop: None,
            })
        }
        CaptureTarget::Display { display_id } => {
            let m = find_monitor(&monitors, *display_id)?;
            Ok(ResolvedWgcTarget::Monitor {
                hmonitor: m.hmonitor,
                crop: None,
            })
        }
        CaptureTarget::Window { window_id, .. } => {
            let hwnd = validate_capturable_window(*window_id)?;
            Ok(ResolvedWgcTarget::Window { hwnd })
        }
        CaptureTarget::Region {
            display_id,
            x,
            y,
            width,
            height,
        } => {
            let m = find_monitor(&monitors, *display_id)?;
            let crop = compute_region_crop_phys(
                m.phys_width as u32,
                m.phys_height as u32,
                m.scale_factor,
                *x,
                *y,
                *width,
                *height,
            )?;
            Ok(ResolvedWgcTarget::Monitor {
                hmonitor: m.hmonitor,
                crop: Some(crop),
            })
        }
    }
}

/// Computes the physical-pixel [`ScreenMap`] matching `target` for Windows mouse
/// telemetry (`WH_MOUSE_LL`) and UIA semantic probing.
pub fn screen_map_for_target(target: &CaptureTarget) -> Result<ScreenMap, CaptureError> {
    let monitors = enumerate_monitors();
    match target {
        CaptureTarget::PrimaryDisplay => {
            let m = primary_monitor(&monitors)?;
            Ok(ScreenMap::new(
                m.phys_left,
                m.phys_top,
                m.phys_width & !1,
                m.phys_height & !1,
            ))
        }
        CaptureTarget::Display { display_id } => {
            let m = find_monitor(&monitors, *display_id)?;
            Ok(ScreenMap::new(
                m.phys_left,
                m.phys_top,
                m.phys_width & !1,
                m.phys_height & !1,
            ))
        }
        CaptureTarget::Window { window_id, .. } => {
            let hwnd = validate_capturable_window(*window_id)?;
            let rc = window_phys_rect(hwnd)
                .ok_or_else(|| CaptureError::Os(format!("window {window_id} has empty bounds")))?;
            let w = (i64::from(rc.right)
                .saturating_sub(i64::from(rc.left))
                .clamp(0, i64::from(i32::MAX)) as i32)
                & !1;
            let h = (i64::from(rc.bottom)
                .saturating_sub(i64::from(rc.top))
                .clamp(0, i64::from(i32::MAX)) as i32)
                & !1;
            if w < 2 || h < 2 {
                return Err(CaptureError::Os(format!(
                    "window {window_id} is too small to capture"
                )));
            }
            Ok(ScreenMap::new(rc.left, rc.top, w, h))
        }
        CaptureTarget::Region {
            display_id,
            x,
            y,
            width,
            height,
        } => {
            let m = find_monitor(&monitors, *display_id)?;
            let crop = compute_region_crop_phys(
                m.phys_width as u32,
                m.phys_height as u32,
                m.scale_factor,
                *x,
                *y,
                *width,
                *height,
            )?;
            Ok(ScreenMap::new(
                m.phys_left.saturating_add(crop.x as i32),
                m.phys_top.saturating_add(crop.y as i32),
                crop.width as i32,
                crop.height as i32,
            ))
        }
    }
}

#[cfg(test)]
#[path = "win_sources_tests.rs"]
mod tests;
