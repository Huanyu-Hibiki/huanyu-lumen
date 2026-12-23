//! Window capture exclusion via Win32 `SetWindowDisplayAffinity`
//! (`WDA_EXCLUDEFROMCAPTURE`, M3-1 slice ⑥: recording bar 0-pixel bleed).

use crate::CaptureError;

/// Excludes or restores a top-level window from desktop/WGC screen capture.
pub fn set_window_capture_excluded(hwnd: isize, excluded: bool) -> Result<(), CaptureError> {
    if hwnd == 0 {
        return Err(CaptureError::Os("invalid null HWND".into()));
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
        unsafe { SetWindowDisplayAffinity(HWND(hwnd as *mut _), affinity) }
            .map_err(|e| CaptureError::Os(format!("SetWindowDisplayAffinity: {e}")))?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = excluded;
        Err(CaptureError::Os(
            "window capture exclusion unsupported on this platform".into(),
        ))
    }
}

/// Queries whether `hwnd` currently carries `WDA_EXCLUDEFROMCAPTURE`.
pub fn is_window_capture_excluded(hwnd: isize) -> Result<bool, CaptureError> {
    if hwnd == 0 {
        return Err(CaptureError::Os("invalid null HWND".into()));
    }
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{
            GetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE,
        };
        let mut affinity = 0_u32;
        // SAFETY: caller passes a live top-level HWND; `affinity` is a valid out pointer.
        unsafe { GetWindowDisplayAffinity(HWND(hwnd as *mut _), &mut affinity) }
            .map_err(|e| CaptureError::Os(format!("GetWindowDisplayAffinity: {e}")))?;
        Ok(affinity == WDA_EXCLUDEFROMCAPTURE.0)
    }
    #[cfg(not(windows))]
    {
        Err(CaptureError::Os(
            "window capture exclusion unsupported on this platform".into(),
        ))
    }
}

/// RAII guard applying `WDA_EXCLUDEFROMCAPTURE` and restoring `WDA_NONE` on
/// explicit [`Self::release`] or [`Drop`].
#[derive(Debug)]
pub struct CaptureExclusionGuard {
    hwnd: isize,
    active: bool,
}

impl CaptureExclusionGuard {
    pub fn exclude(hwnd: isize) -> Result<Self, CaptureError> {
        set_window_capture_excluded(hwnd, true)?;
        Ok(Self { hwnd, active: true })
    }

    pub fn release(mut self) -> Result<(), CaptureError> {
        if self.active {
            self.active = false;
            set_window_capture_excluded(self.hwnd, false)?;
        }
        Ok(())
    }
}

impl Drop for CaptureExclusionGuard {
    fn drop(&mut self) {
        if self.active {
            self.active = false;
            let _ = set_window_capture_excluded(self.hwnd, false);
        }
    }
}
