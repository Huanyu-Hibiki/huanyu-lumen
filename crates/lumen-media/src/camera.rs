//! Camera capture seam (`CameraSource`, M3-1 slice ⑤).
//!
//! Real Windows adapter: [`MfCameraSource`] using Media Foundation video capture
//! (`MFEnumDeviceSources` → `IMFSourceReader` with NV12 output). Offline /
//! headless test adapter: [`SyntheticCameraSource`].

use std::time::{Duration, Instant};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum CameraError {
    #[error("no camera device available")]
    NoDevice,
    #[error("media foundation camera: {0}")]
    MediaFoundation(String),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CameraDeviceInfo {
    pub index: usize,
    pub name: String,
    pub symbolic_link: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CameraInfo {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

/// One tightly packed NV12 camera frame (`width * height * 3 / 2` bytes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CameraFrame {
    pub width: u32,
    pub height: u32,
    pub nv12: Vec<u8>,
}

pub trait CameraSource: Send {
    fn info(&self) -> CameraInfo;
    fn read_frame(&mut self) -> Result<Option<CameraFrame>, CameraError>;
}

/// Deterministic animated NV12 camera double for tests and headless verification.
pub struct SyntheticCameraSource {
    info: CameraInfo,
    frame_index: u64,
    max_frames: Option<u64>,
    start: Option<Instant>,
}

impl SyntheticCameraSource {
    pub fn new(width: u32, height: u32, fps: u32) -> Self {
        Self {
            info: CameraInfo {
                width,
                height,
                fps: fps.max(1),
            },
            frame_index: 0,
            max_frames: None,
            start: None,
        }
    }

    pub fn with_max_frames(mut self, max_frames: u64) -> Self {
        self.max_frames = Some(max_frames);
        self
    }
}

impl CameraSource for SyntheticCameraSource {
    fn info(&self) -> CameraInfo {
        self.info
    }

    fn read_frame(&mut self) -> Result<Option<CameraFrame>, CameraError> {
        if let Some(limit) = self.max_frames
            && self.frame_index >= limit
        {
            return Ok(None);
        }
        let started = *self.start.get_or_insert_with(Instant::now);
        if self.max_frames.is_none() {
            let target_us =
                (self.frame_index as u128 * 1_000_000) / u128::from(self.info.fps.max(1));
            let elapsed_us = started.elapsed().as_micros();
            if target_us > elapsed_us {
                let wait = (target_us - elapsed_us).min(50_000) as u64;
                std::thread::sleep(Duration::from_micros(wait));
            }
        }
        let (w, h) = (self.info.width as usize, self.info.height as usize);
        let y_len = w * h;
        let mut nv12 = vec![128_u8; y_len * 3 / 2];
        let bar_x = ((self.frame_index as usize) * 7) % w.max(1);
        for y in 0..h {
            let base_luma = (48 + ((y * 120) / h.max(1))) as u8;
            let row = &mut nv12[y * w..(y + 1) * w];
            row.fill(base_luma);
            for dx in 0..24.min(w) {
                row[(bar_x + dx) % w] = 220;
            }
        }
        self.frame_index += 1;
        Ok(Some(CameraFrame {
            width: self.info.width,
            height: self.info.height,
            nv12,
        }))
    }
}

#[cfg(windows)]
fn mf_cam_err(ctx: &'static str) -> impl Fn(windows::core::Error) -> CameraError {
    move |e| CameraError::MediaFoundation(format!("{ctx}: {e}"))
}

#[cfg(windows)]
fn get_attr_string(
    attrs: &windows::Win32::Media::MediaFoundation::IMFAttributes,
    key: &windows::core::GUID,
) -> String {
    let Ok(len) = (unsafe { attrs.GetStringLength(key) }) else {
        return String::new();
    };
    let mut buf = vec![0_u16; len as usize + 1];
    if unsafe { attrs.GetString(key, &mut buf, None) }.is_err() {
        return String::new();
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

#[cfg(windows)]
fn enum_vidcap_activates()
-> Result<Vec<windows::Win32::Media::MediaFoundation::IMFActivate>, CameraError> {
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::CoTaskMemFree;
    unsafe {
        let mut attrs: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attrs, 1).map_err(mf_cam_err("MFCreateAttributes"))?;
        let attrs = attrs.ok_or_else(|| {
            CameraError::MediaFoundation("MFCreateAttributes returned none".into())
        })?;
        attrs
            .SetGUID(
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
            )
            .map_err(mf_cam_err("set VIDCAP source type"))?;
        let mut raw_ptr: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut count = 0_u32;
        MFEnumDeviceSources(&attrs, &mut raw_ptr, &mut count)
            .map_err(mf_cam_err("MFEnumDeviceSources"))?;
        let mut out = Vec::with_capacity(count as usize);
        if !raw_ptr.is_null() {
            let slice = std::slice::from_raw_parts_mut(raw_ptr, count as usize);
            for slot in slice.iter_mut() {
                if let Some(a) = slot.take() {
                    out.push(a);
                }
            }
            CoTaskMemFree(Some(raw_ptr as *const _));
        }
        Ok(out)
    }
}

/// Enumerates attached video capture devices without opening them.
#[cfg(windows)]
pub fn list_cameras() -> Result<Vec<CameraDeviceInfo>, CameraError> {
    use windows::Win32::Media::MediaFoundation::{
        MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME,
        MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK,
    };
    use windows::core::Interface;
    crate::mf::ensure_com().map_err(CameraError::MediaFoundation)?;
    let mf_session = crate::mf::MfSession::start().map_err(CameraError::MediaFoundation)?;
    let result = (|| -> Result<Vec<CameraDeviceInfo>, CameraError> {
        let activates = enum_vidcap_activates()?;
        let mut devices = Vec::with_capacity(activates.len());
        for (index, act) in activates.iter().enumerate() {
            let attrs: windows::Win32::Media::MediaFoundation::IMFAttributes = act
                .cast()
                .map_err(mf_cam_err("cast activate to IMFAttributes"))?;
            devices.push(CameraDeviceInfo {
                index,
                name: get_attr_string(&attrs, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME),
                symbolic_link: get_attr_string(
                    &attrs,
                    &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK,
                ),
            });
        }
        Ok(devices)
    })();
    drop(mf_session);
    result
}

/// Windows Media Foundation camera capture source outputting compact NV12 frames.
#[cfg(windows)]
pub struct MfCameraSource {
    reader: Option<windows::Win32::Media::MediaFoundation::IMFSourceReader>,
    source: Option<windows::Win32::Media::MediaFoundation::IMFMediaSource>,
    info: CameraInfo,
    y_stride: u32,
    /// Must remain the last field so COM objects drop strictly before `MFShutdown`.
    _mf_session: crate::mf::MfSession,
}

#[cfg(windows)]
impl MfCameraSource {
    pub fn open(device_index: usize) -> Result<Self, CameraError> {
        use windows::Win32::Media::MediaFoundation::*;
        crate::mf::ensure_com().map_err(CameraError::MediaFoundation)?;
        let mf_session = crate::mf::MfSession::start().map_err(CameraError::MediaFoundation)?;
        let activates = enum_vidcap_activates()?;
        let Some(activate) = activates.into_iter().nth(device_index) else {
            return Err(CameraError::NoDevice);
        };
        let (source, reader, info, y_stride) = unsafe {
            struct SourceGuard(Option<IMFMediaSource>);
            impl Drop for SourceGuard {
                fn drop(&mut self) {
                    if let Some(s) = self.0.take() {
                        unsafe {
                            let _ = s.Shutdown();
                        }
                    }
                }
            }
            let source: IMFMediaSource = activate
                .ActivateObject()
                .map_err(mf_cam_err("ActivateObject"))?;
            let mut guard = SourceGuard(Some(source));
            let source_ref = guard.0.as_ref().expect("source guard live");
            let mut attrs: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attrs, 1).map_err(mf_cam_err("MFCreateAttributes"))?;
            let attrs = attrs.ok_or_else(|| {
                CameraError::MediaFoundation("MFCreateAttributes returned none".into())
            })?;
            attrs
                .SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)
                .map_err(mf_cam_err("enable video processing"))?;
            let reader = MFCreateSourceReaderFromMediaSource(source_ref, Some(&attrs))
                .map_err(mf_cam_err("MFCreateSourceReaderFromMediaSource"))?;
            reader
                .SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)
                .map_err(mf_cam_err("deselect streams"))?;
            reader
                .SetStreamSelection(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32, true)
                .map_err(mf_cam_err("select video stream"))?;
            let mtype = MFCreateMediaType().map_err(mf_cam_err("MFCreateMediaType"))?;
            mtype
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .map_err(mf_cam_err("major type"))?;
            mtype
                .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)
                .map_err(mf_cam_err("NV12 subtype"))?;
            reader
                .SetCurrentMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32, None, &mtype)
                .map_err(mf_cam_err("SetCurrentMediaType(NV12)"))?;
            let actual = reader
                .GetCurrentMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32)
                .map_err(mf_cam_err("GetCurrentMediaType"))?;
            let packed = actual
                .GetUINT64(&MF_MT_FRAME_SIZE)
                .map_err(mf_cam_err("frame size"))?;
            let width = ((packed >> 32) as u32) & !1;
            let height = (packed as u32) & !1;
            let raw_stride = actual.GetUINT32(&MF_MT_DEFAULT_STRIDE).unwrap_or(width) as i32;
            if raw_stride < 0 {
                return Err(CameraError::MediaFoundation(format!(
                    "negative camera stride {raw_stride} is unsupported"
                )));
            }
            let y_stride = (raw_stride as u32).max(width);
            let fps = actual
                .GetUINT64(&MF_MT_FRAME_RATE)
                .ok()
                .and_then(|p| {
                    let (n, d) = ((p >> 32) as u32, (p & 0xffff_ffff) as u32);
                    (n > 0 && d > 0).then(|| (n / d).max(1))
                })
                .unwrap_or(30);
            let source = guard.0.take().expect("source guard live");
            (source, reader, CameraInfo { width, height, fps }, y_stride)
        };
        Ok(Self {
            reader: Some(reader),
            source: Some(source),
            info,
            y_stride,
            _mf_session: mf_session,
        })
    }
}

#[cfg(windows)]
impl CameraSource for MfCameraSource {
    fn info(&self) -> CameraInfo {
        self.info
    }

    fn read_frame(&mut self) -> Result<Option<CameraFrame>, CameraError> {
        use windows::Win32::Media::MediaFoundation::*;
        let Some(reader) = self.reader.as_ref() else {
            return Ok(None);
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(250);
        loop {
            let mut stream_idx = 0_u32;
            let mut flags = 0_u32;
            let mut ts = 0_i64;
            let mut sample: Option<IMFSample> = None;
            unsafe {
                reader
                    .ReadSample(
                        MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
                        0,
                        Some(&mut stream_idx),
                        Some(&mut flags),
                        Some(&mut ts),
                        Some(&mut sample),
                    )
                    .map_err(mf_cam_err("ReadSample"))?;
            }
            if flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
                return Ok(None);
            }
            let Some(sample) = sample else {
                if std::time::Instant::now() >= deadline {
                    return Ok(None);
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
                continue;
            };
            let (w, h, stride) = (
                self.info.width as usize,
                self.info.height as usize,
                self.y_stride as usize,
            );
            unsafe {
                let buf = sample
                    .ConvertToContiguousBuffer()
                    .map_err(mf_cam_err("ConvertToContiguousBuffer"))?;
                let mut data: *mut u8 = std::ptr::null_mut();
                let mut len = 0_u32;
                buf.Lock(&mut data, None, Some(&mut len))
                    .map_err(mf_cam_err("Lock"))?;
                let need = stride * h + stride * (h / 2);
                if data.is_null() || (len as usize) < need {
                    let _ = buf.Unlock();
                    return Err(CameraError::MediaFoundation(format!(
                        "truncated NV12 frame: len={len}, need={need}"
                    )));
                }
                let src = std::slice::from_raw_parts(data, len as usize);
                let mut nv12 = Vec::with_capacity(w * h * 3 / 2);
                for row in 0..h {
                    nv12.extend_from_slice(&src[row * stride..row * stride + w]);
                }
                let uv_base = stride * h;
                for row in 0..h / 2 {
                    nv12.extend_from_slice(
                        &src[uv_base + row * stride..uv_base + row * stride + w],
                    );
                }
                let _ = buf.Unlock();
                return Ok(Some(CameraFrame {
                    width: self.info.width,
                    height: self.info.height,
                    nv12,
                }));
            }
        }
    }
}

#[cfg(windows)]
impl Drop for MfCameraSource {
    fn drop(&mut self) {
        self.reader.take();
        if let Some(source) = self.source.take() {
            unsafe {
                let _ = source.Shutdown();
            }
        }
    }
}

/// MTA COM objects have no thread affinity.
#[cfg(windows)]
unsafe impl Send for MfCameraSource {}
