//! Window capture exclusion:
//! - Windows: `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` (M3-1 slice ⑥).
//! - macOS: `NSWindow.setSharingType(NSWindowSharingNone)` (M3-2 slice ④).

use crate::CaptureError;

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn lumen_mac_set_window_excluded(ns_window_ptr: *mut core::ffi::c_void, excluded: i32) -> i32;
    fn lumen_mac_is_window_excluded(
        ns_window_ptr: *mut core::ffi::c_void,
        out_excluded: *mut i32,
    ) -> i32;
}

/// Excludes or restores a top-level window (`HWND` on Windows, `NSWindow*` on macOS)
/// from desktop screen capture.
pub fn set_window_capture_excluded(handle: isize, excluded: bool) -> Result<(), CaptureError> {
    if handle == 0 {
        return Err(CaptureError::Os("invalid null window handle".into()));
    }
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{
            SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
        };
        let affinity = if excluded {
            WDA_EXCLUDEFROMCAPTURE
        } else {
            WDA_NONE
        };
        // SAFETY: caller passes a live top-level HWND owned by this process;
        // invalid handles return an error via `Result`.
        unsafe { SetWindowDisplayAffinity(HWND(handle as *mut _), affinity) }
            .map_err(|e| CaptureError::Os(format!("SetWindowDisplayAffinity: {e}")))?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        let rc = unsafe {
            lumen_mac_set_window_excluded(handle as *mut core::ffi::c_void, i32::from(excluded))
        };
        if rc != 0 {
            return Err(CaptureError::Os("NSWindow.setSharingType failed".into()));
        }
        Ok(())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = excluded;
        Err(CaptureError::Os(
            "window capture exclusion unsupported on this platform".into(),
        ))
    }
}

/// Queries whether `handle` currently carries capture exclusion.
pub fn is_window_capture_excluded(handle: isize) -> Result<bool, CaptureError> {
    if handle == 0 {
        return Err(CaptureError::Os("invalid null window handle".into()));
    }
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{
            GetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE,
        };
        let mut affinity = 0_u32;
        // SAFETY: caller passes a live top-level HWND; `affinity` is a valid out pointer.
        unsafe { GetWindowDisplayAffinity(HWND(handle as *mut _), &mut affinity) }
            .map_err(|e| CaptureError::Os(format!("GetWindowDisplayAffinity: {e}")))?;
        Ok(affinity == WDA_EXCLUDEFROMCAPTURE.0)
    }
    #[cfg(target_os = "macos")]
    {
        let mut out = 0_i32;
        let rc =
            unsafe { lumen_mac_is_window_excluded(handle as *mut core::ffi::c_void, &mut out) };
        if rc != 0 {
            return Err(CaptureError::Os("NSWindow.sharingType query failed".into()));
        }
        Ok(out != 0)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Err(CaptureError::Os(
            "window capture exclusion unsupported on this platform".into(),
        ))
    }
}

/// RAII guard applying capture exclusion and restoring normal visibility on
/// explicit [`Self::release`] or [`Drop`].
#[derive(Debug)]
pub struct CaptureExclusionGuard {
    handle: isize,
    active: bool,
}

impl CaptureExclusionGuard {
    pub fn exclude(handle: isize) -> Result<Self, CaptureError> {
        set_window_capture_excluded(handle, true)?;
        Ok(Self {
            handle,
            active: true,
        })
    }

    pub fn release(mut self) -> Result<(), CaptureError> {
        if self.active {
            self.active = false;
            set_window_capture_excluded(self.handle, false)?;
        }
        Ok(())
    }
}

impl Drop for CaptureExclusionGuard {
    fn drop(&mut self) {
        if self.active {
            self.active = false;
            let _ = set_window_capture_excluded(self.handle, false);
        }
    }
}
