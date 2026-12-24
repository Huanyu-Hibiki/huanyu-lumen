//! `FrameDecoder` seam (§4 seam-table row 3) and the Media Foundation NV12
//! decoder (decision T1/T5: OS codecs only, no GPL).
//!
//! Contract: open a media file once, then either seek-and-read (P0 scrubbing,
//! low-GOP bound: the frame lands within the source GOP of the target) or
//! read sequentially (playback). Frames come out as owned NV12 planes with
//! explicit strides — Media Foundation pads rows, and the GPU upload path
//! (`lumen-render::Nv12Frame`) consumes strides natively.

use std::path::Path;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum DecoderError {
    #[error("decoder not implemented yet: {0}")]
    NotImplemented(&'static str),
    #[error("media foundation: {0}")]
    MediaFoundation(String),
    #[error("unsupported media: {0}")]
    Unsupported(String),
}

/// Static description of the opened media stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecoderInfo {
    pub width: u32,
    pub height: u32,
    /// Presentation duration of the stream (best effort; MF reports 100ns).
    pub duration_us: i64,
}

/// One decoded NV12 frame with owned planes (strides may exceed width).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedFrame {
    pub width: u32,
    pub height: u32,
    pub y: Vec<u8>,
    pub y_stride: u32,
    pub uv: Vec<u8>,
    pub uv_stride: u32,
    /// Presentation timestamp of the returned frame, microseconds.
    pub pts_us: i64,
}

/// Platform frame decoder seam. Real adapters: `WinMfDecoder` (Windows),
/// `MacVtDecoder` (M3+), plus offline synthetic adapters in tests.
///
/// `Send` because the P0 engine decodes on a worker thread; Media Foundation
/// runs in the MTA (no apartment affinity), so cross-thread SourceReader
/// calls are supported.
pub trait FrameDecoder: Send {
    fn info(&self) -> &DecoderInfo;

    /// P0 scrubbing path: reposition to `t_us` and return the decoded frame.
    /// With the product's low GOP (≤ 1s, decision T11) the frame is within
    /// one GOP of the target; exact-frame matching is NOT part of the contract.
    fn seek_and_read(&mut self, t_us: i64) -> Result<DecodedFrame, DecoderError>;

    /// Playback path: next frame in decode order, `None` at end of stream.
    fn read_sequential(&mut self) -> Result<Option<DecodedFrame>, DecoderError>;
}

impl FrameDecoder for Box<dyn FrameDecoder> {
    fn info(&self) -> &DecoderInfo {
        (**self).info()
    }

    fn seek_and_read(&mut self, t_us: i64) -> Result<DecodedFrame, DecoderError> {
        (**self).seek_and_read(t_us)
    }

    fn read_sequential(&mut self) -> Result<Option<DecodedFrame>, DecoderError> {
        (**self).read_sequential()
    }
}

/// Opens `path` on the platform decoder.
pub fn open_decoder(path: &Path) -> Result<Box<dyn FrameDecoder>, DecoderError> {
    #[cfg(windows)]
    {
        Ok(Box::new(crate::decoder::WinMfDecoder::open(path)?))
    }
    #[cfg(target_os = "macos")]
    {
        Ok(Box::new(crate::mac_vt::MacVtDecoder::open(path)?))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = path;
        Err(DecoderError::Unsupported(
            "no decoder on this platform".into(),
        ))
    }
}

/// Media Foundation H.264 decoder via `IMFSourceReader`, NV12 output.
/// Mirrors the encoder's lifecycle: `MFStartup` on open, `MFShutdown` on drop.
#[cfg(windows)]
pub struct WinMfDecoder {
    reader: windows::Win32::Media::MediaFoundation::IMFSourceReader,
    info: DecoderInfo,
    /// Luma row stride (NV12 chroma stride equals it).
    y_stride: u32,
    /// Must remain the last field so `reader` drops strictly before `MFShutdown`.
    _mf_session: crate::mf::MfSession,
}

#[cfg(windows)]
impl WinMfDecoder {
    pub fn open(path: &Path) -> Result<Self, DecoderError> {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Media::MediaFoundation::*;
        use windows::Win32::System::Variant::VT_UI8;
        crate::mf::ensure_com().map_err(DecoderError::MediaFoundation)?;
        let mf_session = crate::mf::MfSession::start().map_err(DecoderError::MediaFoundation)?;
        let path_wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let err = |c: &'static str| {
            move |e: windows::core::Error| DecoderError::MediaFoundation(format!("{c}: {e}"))
        };
        let reader = unsafe {
            // 硬解（plan M1-2: "NV12 硬解"）：启用硬件解码 MFT（GPU 解码、
            // 系统内存 NV12 输出）。实测 D3D manager 直连 GPU 表面路径在
            // 本机不确定（Lock 偶发 0xC0000005），此形态稳定且同样硬解。
            let mut attrs: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attrs, 0).map_err(err("MFCreateAttributes"))?;
            let attrs = attrs.ok_or_else(|| {
                DecoderError::MediaFoundation("MFCreateAttributes returned none".into())
            })?;
            attrs
                .SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)
                .map_err(err("enable hardware transforms"))?;

            MFCreateSourceReaderFromURL(
                windows::core::PCWSTR::from_raw(path_wide.as_ptr()),
                Some(&attrs),
            )
            .map_err(err("MFCreateSourceReaderFromURL"))?
        };

        unsafe {
            reader
                .SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)
                .map_err(err("deselect all streams"))?;
            reader
                .SetStreamSelection(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32, true)
                .map_err(err("select video stream"))?;

            let mtype = MFCreateMediaType().map_err(err("MFCreateMediaType"))?;
            mtype
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .map_err(err("major type"))?;
            mtype
                .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)
                .map_err(err("NV12 subtype"))?;
            reader
                .SetCurrentMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32, None, &mtype)
                .map_err(err("SetCurrentMediaType(NV12)"))?;

            // The resolved type carries the real frame size and stride (the
            // decoder may align rows beyond the coded width).
            let actual = reader
                .GetCurrentMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32)
                .map_err(err("GetCurrentMediaType"))?;
            let packed = actual
                .GetUINT64(&MF_MT_FRAME_SIZE)
                .map_err(err("frame size"))?;
            let width = (packed >> 32) as u32;
            let height = packed as u32;
            let raw_stride = actual
                .GetUINT32(&MF_MT_DEFAULT_STRIDE)
                .map_err(err("default stride"))? as i32;
            if raw_stride < 0 {
                return Err(DecoderError::Unsupported(format!(
                    "negative (bottom-up) video stride {raw_stride} is unsupported"
                )));
            }
            let y_stride = (raw_stride as u32).max(width);
            let dur_var = reader
                .GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)
                .map_err(err("duration"))?;
            let duration = if dur_var.Anonymous.Anonymous.vt == VT_UI8 {
                dur_var
                    .Anonymous
                    .Anonymous
                    .Anonymous
                    .uhVal
                    .min(i64::MAX as u64) as i64
            } else {
                0
            };
            Ok(WinMfDecoder {
                reader,
                info: DecoderInfo {
                    width,
                    height,
                    duration_us: duration / 10,
                },
                y_stride,
                _mf_session: mf_session,
            })
        }
    }

    /// Reads one frame sequentially (or `None` at EOS) and detaches the NV12
    /// planes into owned buffers.
    fn read_frame(&mut self) -> Result<Option<DecodedFrame>, DecoderError> {
        use windows::Win32::Media::MediaFoundation::*;
        let err = |c: &'static str| {
            move |e: windows::core::Error| DecoderError::MediaFoundation(format!("{c}: {e}"))
        };
        unsafe {
            let mut actual_stream = 0u32;
            let mut flags = 0u32;
            let mut timestamp = 0i64;
            let mut sample: Option<IMFSample> = None;
            self.reader
                .ReadSample(
                    MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
                    0,
                    Some(&mut actual_stream),
                    Some(&mut flags),
                    Some(&mut timestamp),
                    Some(&mut sample),
                )
                .map_err(err("ReadSample"))?;
            if flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
                return Ok(None);
            }
            let sample = match sample {
                Some(sample) => sample,
                None => return Ok(None),
            };
            let pts_us = sample.GetSampleTime().map_err(err("GetSampleTime"))? / 10;

            let contiguous = sample
                .ConvertToContiguousBuffer()
                .map_err(err("ConvertToContiguousBuffer"))?;
            let mut data: *mut u8 = std::ptr::null_mut();
            let mut len = 0u32;
            contiguous
                .Lock(&mut data, None, Some(&mut len))
                .map_err(err("buffer lock"))?;
            let (width, height) = (self.info.width, self.info.height);
            let y_stride = self.y_stride;
            let y_len = (y_stride as usize) * (height as usize);
            let uv_stride = y_stride;
            let uv_len = (uv_stride as usize) * ((height as usize) / 2);
            if data.is_null() || (len as usize) < y_len + uv_len {
                let _ = contiguous.Unlock();
                return Err(DecoderError::MediaFoundation(format!(
                    "truncated NV12 sample buffer: len={len}, need={}",
                    y_len + uv_len
                )));
            }
            let bytes = std::slice::from_raw_parts(data, len as usize);
            let y = bytes[..y_len].to_vec();
            let uv = bytes[y_len..y_len + uv_len].to_vec();
            contiguous.Unlock().map_err(err("buffer unlock"))?;

            Ok(Some(DecodedFrame {
                width,
                height,
                y,
                y_stride,
                uv,
                uv_stride,
                pts_us,
            }))
        }
    }
}

/// Low-GOP seek quantum (decision T11: GOP = 1 s, recorded in the manifest
/// `gop_us`). Scrub seeks quantise down to the GOP boundary, which is a
/// keyframe — one frame of decode per seek instead of up to a full GOP of
/// forward decoding (measured: p95 37.97 ms → well under the 33 ms gate).
#[cfg(windows)]
const SEEK_GOP_US: i64 = 1_000_000;

#[cfg(windows)]
impl FrameDecoder for WinMfDecoder {
    fn info(&self) -> &DecoderInfo {
        &self.info
    }

    fn seek_and_read(&mut self, t_us: i64) -> Result<DecodedFrame, DecoderError> {
        use std::mem::ManuallyDrop;
        use windows::Win32::Media::MediaFoundation::*;
        use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PROPVARIANT_0_0};
        use windows::Win32::System::Variant::VT_I8;
        use windows::core::GUID;
        // P0 scrubbing quantises to the GOP boundary: the position lands on
        // the keyframe itself, so `ReadSample` returns after decoding exactly
        // one frame. Sequential playback (the P0 DAG's refinement step)
        // decodes forward from here for exact frames.
        let gop_start = t_us.max(0).div_euclid(SEEK_GOP_US) * SEEK_GOP_US;
        // Media Foundation counts 100ns units; the position PROPVARIANT is
        // constructed by hand (windows-rs ships no From<i64> for PROPVARIANT).
        let mut inner = PROPVARIANT_0_0 {
            vt: VT_I8,
            ..Default::default()
        };
        let trace = std::env::var("LUMEN_SEEK_TRACE").is_ok();
        let t0 = std::time::Instant::now();
        unsafe {
            inner.Anonymous.hVal = gop_start.saturating_mul(10);
            let mut value = PROPVARIANT::default();
            value.Anonymous.Anonymous = ManuallyDrop::new(inner);
            // Flush first so SetCurrentPosition does not drain the decode
            // pipeline inside the seek (measured: the drain dominates).
            self.reader
                .Flush(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32)
                .map_err(crate::mf::decoder_err("Flush"))?;
            self.reader
                .SetCurrentPosition(&GUID::zeroed(), &value)
                .map_err(crate::mf::decoder_err("SetCurrentPosition"))?;
        }
        let t1 = std::time::Instant::now();
        let frame = self
            .read_frame()?
            .ok_or_else(|| DecoderError::Unsupported(format!("no frame at or after {t_us}µs")));
        let t2 = std::time::Instant::now();
        if trace {
            eprintln!(
                "[seek-trace] target={t_us} gop={gop_start} pos={}ms read={}ms pts={}",
                (t1 - t0).as_secs_f64() * 1000.0,
                (t2 - t1).as_secs_f64() * 1000.0,
                frame.as_ref().map(|f| f.pts_us).unwrap_or(-1),
            );
        }
        frame
    }

    fn read_sequential(&mut self) -> Result<Option<DecodedFrame>, DecoderError> {
        self.read_frame()
    }
}

/// COM wrapper (IMFSourceReader) is `!Send` by default, but Media Foundation
/// is initialised in the MTA (`CoInitializeEx(COINIT_MULTITHREADED)`), which
/// has no apartment affinity: calling the reader from the decode worker
/// thread is supported and is the documented SourceReader threading model.
#[cfg(windows)]
unsafe impl Send for WinMfDecoder {}
