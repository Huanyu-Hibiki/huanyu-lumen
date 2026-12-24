//! Windows top-level shareable window enumeration and geometry helpers
//! (split from `win_sources.rs` so both stay well under 400 lines).

#![cfg(windows)]

use std::ffi::c_void;
use std::path::Path;

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GWL_EXSTYLE, GetClassNameW, GetDesktopWindow, GetShellWindow, GetWindowLongW,
    GetWindowRect, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
    IsWindow, IsWindowVisible, WS_EX_TOOLWINDOW,
};
use windows::core::{BOOL, PWSTR};

use crate::CaptureError;
use crate::session_config::CaptureWindowInfo;
use crate::win_sources::WinMonitor;

pub(crate) fn is_shell_window_class(class: &str) -> bool {
    matches!(
        class,
        "Progman"
            | "WorkerW"
            | "Windows.UI.Core.CoreWindow"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
    )
}

fn is_desktop_shell_window(hwnd: HWND) -> bool {
    let shell = unsafe { GetShellWindow() };
    let desktop = unsafe { GetDesktopWindow() };
    if (!shell.0.is_null() && hwnd == shell) || (!desktop.0.is_null() && hwnd == desktop) {
        return true;
    }
    is_shell_window_class(&window_class_name(hwnd))
}

/// Reconstructs a Win32 `HWND` from a 32-bit `window_id` using sign-extension
/// (matching Win32 `LongToHandle` for 32-bit User32 handles on 64-bit Windows).
pub(crate) fn hwnd_from_window_id(window_id: u32) -> HWND {
    HWND((window_id as i32 as isize) as *mut c_void)
}

pub(crate) fn validate_capturable_window(window_id: u32) -> Result<HWND, CaptureError> {
    if window_id == 0 {
        return Err(CaptureError::Os("window 0 is invalid".into()));
    }
    let hwnd = hwnd_from_window_id(window_id);
    if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        return Err(CaptureError::Os(format!(
            "window {window_id} is no longer valid"
        )));
    }
    if !unsafe { IsWindowVisible(hwnd) }.as_bool()
        || unsafe { IsIconic(hwnd) }.as_bool()
        || is_cloaked(hwnd)
        || is_desktop_shell_window(hwnd)
    {
        return Err(CaptureError::Os(format!(
            "window {window_id} is hidden, minimized, cloaked, or a desktop shell window"
        )));
    }
    Ok(hwnd)
}

pub(crate) fn window_phys_rect(hwnd: HWND) -> Option<RECT> {
    let mut rc = RECT::default();
    let dwm_ok = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut rc as *mut RECT).cast::<c_void>(),
            std::mem::size_of::<RECT>() as u32,
        )
    }
    .is_ok();
    if dwm_ok && rc.right > rc.left && rc.bottom > rc.top {
        return Some(rc);
    }
    unsafe { GetWindowRect(hwnd, &mut rc) }.ok()?;
    (rc.right > rc.left && rc.bottom > rc.top).then_some(rc)
}

fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    let ok = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        )
    }
    .is_ok();
    ok && cloaked != 0
}

fn process_stem(pid: u32) -> Option<String> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buf = [0_u16; 512];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_FORMAT(0),
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
    }
    .is_ok();
    unsafe {
        let _ = CloseHandle(handle);
    }
    if !ok || len == 0 {
        return None;
    }
    let path = String::from_utf16_lossy(&buf[..len as usize]);
    Path::new(&path)
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::to_owned)
}

fn window_title(hwnd: HWND) -> String {
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0_u16; (len as usize) + 1];
    let got = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if got <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..got as usize])
        .trim()
        .to_owned()
}

fn window_class_name(hwnd: HWND) -> String {
    let mut buf = [0_u16; 128];
    let got = unsafe { GetClassNameW(hwnd, &mut buf) };
    if got <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..got as usize])
}

struct EnumWinCtx<'a> {
    exclude_pid: u32,
    monitors: &'a [WinMonitor],
    out: Vec<CaptureWindowInfo>,
}

unsafe extern "system" fn enum_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let ctx = unsafe { &mut *(lparam.0 as *mut EnumWinCtx<'_>) };
        if !unsafe { IsWindowVisible(hwnd) }.as_bool() || unsafe { IsIconic(hwnd) }.as_bool() {
            return;
        }
        let ex_style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
        if (ex_style & WS_EX_TOOLWINDOW.0) != 0 || is_cloaked(hwnd) || is_desktop_shell_window(hwnd)
        {
            return;
        }
        let mut pid = 0_u32;
        let _ = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid == 0 || pid == ctx.exclude_pid {
            return;
        }
        let title = window_title(hwnd);
        if title.is_empty() {
            return;
        }
        let Some(rc) = window_phys_rect(hwnd) else {
            return;
        };
        let phys_w = i64::from(rc.right).saturating_sub(i64::from(rc.left));
        let phys_h = i64::from(rc.bottom).saturating_sub(i64::from(rc.top));
        if phys_w < 64 || phys_h < 64 {
            return;
        }
        let cx = i64::from(rc.left).saturating_add(phys_w / 2);
        let cy = i64::from(rc.top).saturating_add(phys_h / 2);
        let mon = ctx
            .monitors
            .iter()
            .find(|m| m.phys_contains(cx, cy))
            .or_else(|| ctx.monitors.first());
        let (x, y, width, height, display_id) = if let Some(m) = mon {
            let (ox, oy) = m.logical_origin();
            let dx = i64::from(rc.left).saturating_sub(i64::from(m.phys_left)) as f64;
            let dy = i64::from(rc.top).saturating_sub(i64::from(m.phys_top)) as f64;
            (
                ox.saturating_add((dx / m.scale_factor).round() as i32),
                oy.saturating_add((dy / m.scale_factor).round() as i32),
                (phys_w as f64 / m.scale_factor).round().max(1.0) as u32,
                (phys_h as f64 / m.scale_factor).round().max(1.0) as u32,
                Some(m.display_id),
            )
        } else {
            (
                rc.left,
                rc.top,
                phys_w.clamp(1, i64::from(u32::MAX)) as u32,
                phys_h.clamp(1, i64::from(u32::MAX)) as u32,
                None,
            )
        };
        let app_name = process_stem(pid).unwrap_or_else(|| window_class_name(hwnd));
        // User32 HWNDs are guaranteed 32-bit values on 64-bit Windows.
        let window_id = hwnd.0 as isize as i32 as u32;
        ctx.out.push(CaptureWindowInfo {
            window_id,
            pid,
            app_name,
            title,
            x,
            y,
            width,
            height,
            display_id,
        });
    }));
    BOOL(1)
}

pub(crate) fn enumerate_shareable_windows(
    exclude_pid: u32,
    monitors: &[WinMonitor],
) -> Vec<CaptureWindowInfo> {
    let mut ctx = EnumWinCtx {
        exclude_pid,
        monitors,
        out: Vec::new(),
    };
    let ptr = (&mut ctx as *mut EnumWinCtx<'_>) as isize;
    unsafe {
        let _ = EnumWindows(Some(enum_windows_proc), LPARAM(ptr));
    }
    ctx.out
}
