//! macOS Vision OCR adapter (`MacVisionOcrEngine`, M3-2 slice ④):
//! `VNRecognizeTextRequest` configured for `zh-Hans` + `en-US` accurate mode.

#![cfg(target_os = "macos")]

use std::ffi::{CStr, CString, c_char, c_void};

use crate::CaptureError;
use crate::ocr::OcrEngineSeam;

const ERR_CAP: usize = 512;

type LineCb = extern "C" fn(ctx: *mut c_void, utf8: *const c_char);

unsafe extern "C" {
    fn lumen_mac_vision_ocr_gray8(
        width: u32,
        height: u32,
        gray: *const u8,
        on_line: LineCb,
        ctx: *mut c_void,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> i32;
    fn lumen_mac_render_text_gray8(
        width: u32,
        height: u32,
        utf8_text: *const c_char,
        out_gray: *mut u8,
    ) -> i32;
}

extern "C" fn collect_line(ctx: *mut c_void, utf8: *const c_char) {
    if ctx.is_null() || utf8.is_null() {
        return;
    }
    let out = unsafe { &mut *(ctx as *mut Vec<String>) };
    let line = unsafe { CStr::from_ptr(utf8) }
        .to_string_lossy()
        .trim()
        .to_owned();
    if !line.is_empty() {
        out.push(line);
    }
}

/// Real macOS Vision framework OCR engine (`zh-Hans`, `en-US`).
#[derive(Debug, Default, Clone, Copy)]
pub struct MacVisionOcrEngine;

impl OcrEngineSeam for MacVisionOcrEngine {
    fn recognize_gray8(
        &self,
        width: u32,
        height: u32,
        gray: &[u8],
    ) -> Result<Vec<String>, CaptureError> {
        let expected = (width as usize).saturating_mul(height as usize);
        if width == 0 || height == 0 || gray.len() != expected {
            return Err(CaptureError::Os(format!(
                "invalid gray8 buffer: {}x{}, len={}, expected={expected}",
                width,
                height,
                gray.len()
            )));
        }
        let mut lines = Vec::<String>::new();
        let mut err = [0 as c_char; ERR_CAP];
        let rc = unsafe {
            lumen_mac_vision_ocr_gray8(
                width,
                height,
                gray.as_ptr(),
                collect_line,
                (&mut lines as *mut Vec<String>).cast::<c_void>(),
                err.as_mut_ptr(),
                err.len(),
            )
        };
        if rc != 0 {
            let msg = unsafe { CStr::from_ptr(err.as_ptr()) }
                .to_string_lossy()
                .into_owned();
            return Err(CaptureError::Os(format!("Vision OCR failed: {msg}")));
        }
        Ok(lines)
    }
}

/// Renders UTF-8 text into a white-background 8-bit grayscale buffer using
/// CoreText (safe off-main-thread for real Vision OCR contract tests).
pub fn render_text_gray8_macos(
    width: u32,
    height: u32,
    text: &str,
) -> Result<Vec<u8>, CaptureError> {
    let c_text = CString::new(text).map_err(|e| CaptureError::Os(format!("CString: {e}")))?;
    let mut buf = vec![255_u8; (width as usize).saturating_mul(height as usize)];
    let rc =
        unsafe { lumen_mac_render_text_gray8(width, height, c_text.as_ptr(), buf.as_mut_ptr()) };
    if rc != 0 {
        return Err(CaptureError::Os("CoreText gray8 render failed".into()));
    }
    Ok(buf)
}
