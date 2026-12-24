//! macOS AVFoundation camera capture adapter (`AvfCameraSource`, M3-2 slice ④).
//!
//! Uses `AVCaptureSession` + `AVCaptureVideoDataOutput` configured for compact
//! NV12 (`'420v'`) output through `src/mac_camera_bridge.m`.

#![cfg(target_os = "macos")]

use std::ffi::{CStr, c_char, c_int, c_void};

use crate::camera::{CameraDeviceInfo, CameraError, CameraFrame, CameraInfo, CameraSource};
use crate::mac_vt::{ERR_CAP, c_err_string};

const READ_TIMEOUT_MS: u32 = 250;

type ListCallback = extern "C" fn(ctx: *mut c_void, uid: *const c_char, name: *const c_char);

unsafe extern "C" {
    fn lumen_mac_cam_auth_status() -> c_int;
    fn lumen_mac_cam_list(cb: ListCallback, ctx: *mut c_void) -> c_int;
    fn lumen_mac_cam_open(
        device_index: usize,
        out_w: *mut u32,
        out_h: *mut u32,
        out_fps: *mut u32,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> *mut c_void;
    fn lumen_mac_cam_read(
        handle: *mut c_void,
        dst_buf: *mut u8,
        dst_cap: usize,
        out_w: *mut u32,
        out_h: *mut u32,
        timeout_ms: u32,
    ) -> c_int;
    fn lumen_mac_cam_close(handle: *mut c_void);
}

extern "C" fn collect_camera(ctx: *mut c_void, uid: *const c_char, name: *const c_char) {
    // SAFETY: `ctx` points to the `Vec<CameraDeviceInfo>` created in `list_cameras`.
    let out = unsafe { &mut *(ctx as *mut Vec<CameraDeviceInfo>) };
    let symbolic_link = if uid.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(uid) }
            .to_string_lossy()
            .into_owned()
    };
    let name = if name.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(name) }
            .to_string_lossy()
            .into_owned()
    };
    let index = out.len();
    out.push(CameraDeviceInfo {
        index,
        name,
        symbolic_link,
    });
}

/// Returns `AVAuthorizationStatus` raw value for video:
/// `0` = notDetermined, `1` = restricted, `2` = denied, `3` = authorized.
pub fn camera_authorization_status() -> i32 {
    unsafe { lumen_mac_cam_auth_status() }
}

/// Enumerates attached cameras without prompting TCC camera permission.
pub fn list_cameras() -> Result<Vec<CameraDeviceInfo>, CameraError> {
    let mut devices = Vec::<CameraDeviceInfo>::new();
    let rc = unsafe {
        lumen_mac_cam_list(
            collect_camera,
            (&mut devices as *mut Vec<_>).cast::<c_void>(),
        )
    };
    if rc != 0 {
        return Err(CameraError::MediaFoundation(
            "AVCaptureDeviceDiscoverySession failed".into(),
        ));
    }
    Ok(devices)
}

/// macOS `AVCaptureSession` camera capture source outputting compact NV12 frames.
pub struct AvfCameraSource {
    handle: *mut c_void,
    info: CameraInfo,
    scratch: Vec<u8>,
}

// SAFETY: the Objective-C capture object guards shared state with `NSCondition`
// and is owned exclusively by this Rust wrapper.
unsafe impl Send for AvfCameraSource {}

impl AvfCameraSource {
    pub fn open(device_index: usize) -> Result<Self, CameraError> {
        let mut width = 0_u32;
        let mut height = 0_u32;
        let mut fps = 30_u32;
        let mut err = [0 as c_char; ERR_CAP];
        let handle = unsafe {
            lumen_mac_cam_open(
                device_index,
                &mut width,
                &mut height,
                &mut fps,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        if handle.is_null() {
            let msg = c_err_string(&err);
            if msg == "no_device" {
                return Err(CameraError::NoDevice);
            }
            return Err(CameraError::MediaFoundation(format!("avf camera: {msg}")));
        }
        // The session is already running: on a geometry failure close it here,
        // otherwise `Drop` never runs and the camera stays busy.
        let buf_len = match checked_nv12_len(width, height) {
            Ok(len) => len,
            Err(e) => {
                unsafe { lumen_mac_cam_close(handle) };
                return Err(e);
            }
        };
        Ok(Self {
            handle,
            info: CameraInfo {
                width,
                height,
                fps: fps.max(1),
            },
            scratch: vec![0_u8; buf_len],
        })
    }
}

fn checked_nv12_len(width: u32, height: u32) -> Result<usize, CameraError> {
    let w = usize::try_from(width)
        .map_err(|_| CameraError::MediaFoundation("camera width overflow".into()))?;
    let h = usize::try_from(height)
        .map_err(|_| CameraError::MediaFoundation("camera height overflow".into()))?;
    w.checked_mul(h)
        .and_then(|px| px.checked_mul(3))
        .map(|b| b / 2)
        .ok_or_else(|| CameraError::MediaFoundation("camera frame buffer size overflow".into()))
}

impl CameraSource for AvfCameraSource {
    fn info(&self) -> CameraInfo {
        self.info
    }

    fn read_frame(&mut self) -> Result<Option<CameraFrame>, CameraError> {
        if self.handle.is_null() {
            return Ok(None);
        }
        for _ in 0..2 {
            let mut w = 0_u32;
            let mut h = 0_u32;
            let rc = unsafe {
                lumen_mac_cam_read(
                    self.handle,
                    self.scratch.as_mut_ptr(),
                    self.scratch.len(),
                    &mut w,
                    &mut h,
                    READ_TIMEOUT_MS,
                )
            };
            match rc {
                1 => {
                    let len = checked_nv12_len(w, h)?;
                    if len > self.scratch.len() {
                        return Err(CameraError::MediaFoundation(format!(
                            "camera buffer overflow: {w}x{h}"
                        )));
                    }
                    return Ok(Some(CameraFrame {
                        width: w,
                        height: h,
                        nv12: self.scratch[..len].to_vec(),
                    }));
                }
                0 => return Ok(None),
                -2 => {
                    // Dynamic upward resolution change: grow scratch and retry once.
                    let needed = checked_nv12_len(w, h)?;
                    self.scratch.resize(needed, 0);
                }
                _ => {
                    return Err(CameraError::MediaFoundation(
                        "avf camera read failed".into(),
                    ));
                }
            }
        }
        Err(CameraError::MediaFoundation(
            "avf camera resolution changed twice mid-read".into(),
        ))
    }
}

impl Drop for AvfCameraSource {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe { lumen_mac_cam_close(self.handle) };
            self.handle = std::ptr::null_mut();
        }
    }
}
