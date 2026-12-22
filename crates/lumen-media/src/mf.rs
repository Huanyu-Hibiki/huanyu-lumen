//! Windows Media Foundation H.264 encoder (`HardwareCodec` seam, decision T1 / T5).
//!
//! Uses `IMFSinkWriter` with the MF H.264 encoder (hardware MFT when the GPU driver
//! provides one, otherwise the Microsoft software H.264 MFT — both are OS-native and
//! licence-clean). GOP is pinned to one second (`gop_frames = fps`) so recordings stay
//! seekable to within a second (decision T11).

use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows::Win32::Foundation::S_FALSE;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::Variant::{VARIANT, VARIANT_0_0, VT_UI4};
use windows::core::{GUID, Interface, PCWSTR};

use crate::encoder::{EncoderConfig, EncoderError, VideoEncoder, check_frame};

pub(crate) fn decoder_err(
    context: &'static str,
) -> impl Fn(windows::core::Error) -> crate::decoder::DecoderError {
    move |e| crate::decoder::DecoderError::MediaFoundation(format!("{context}: {e}"))
}

fn mf_err(context: &'static str) -> impl Fn(windows::core::Error) -> EncoderError {
    move |e| EncoderError::MediaFoundation(format!("{context}: {e}"))
}

/// Initialises COM (multi-threaded apartment) per thread. S_FALSE ("already
/// initialised") is fine; RPC_E_CHANGED_MODE (thread initialised with a
/// different apartment — Tauri's main thread runs STA) fails cleanly, and
/// callers must therefore open Media Foundation resources on their own
/// (MTA) threads, never on the Tauri main thread.
pub(crate) fn ensure_com() -> Result<(), String> {
    thread_local! {
        static COM_INITED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    COM_INITED.with(|cell| {
        if cell.get() {
            return Ok(());
        }
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.is_ok() || hr == S_FALSE {
            cell.set(true);
            Ok(())
        } else {
            Err(format!("CoInitializeEx failed: {:#x}", hr.0))
        }
    })
}

fn packed_pair(a: u32, b: u32) -> u64 {
    (u64::from(a) << 32) | u64::from(b)
}

/// H.264 encoder writing an MP4 file through Media Foundation.
pub struct WinMfEncoder {
    writer: Option<IMFSinkWriter>,
    stream: u32,
    config: EncoderConfig,
    frames: u64,
    last_pts_us: Option<i64>,
    is_hardware: bool,
    backend_label: String,
}

/// RAII guard balancing `MFStartup` with `MFShutdown` on early error returns.
struct MfSession(bool);
impl MfSession {
    fn start() -> Result<Self, EncoderError> {
        unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL).map_err(mf_err("MFStartup"))? };
        Ok(Self(true))
    }
    fn disarm(&mut self) {
        self.0 = false;
    }
}
impl Drop for MfSession {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                let _ = MFShutdown();
            }
        }
    }
}

impl WinMfEncoder {
    /// Creates the container at `path` and configures the H.264 stream,
    /// preferring hardware MFTs and falling back to the software MFT on error.
    pub fn create(path: &Path, config: EncoderConfig) -> Result<Self, EncoderError> {
        match Self::create_inner(path, config, true) {
            Ok(enc) => Ok(enc),
            Err(hw_err) => {
                eprintln!(
                    "[lumen-media] MF hardware encoder failed ({hw_err}), falling back to software MFT"
                );
                Self::create_inner(path, config, false)
            }
        }
    }

    pub fn is_hardware(&self) -> bool {
        self.is_hardware
    }

    pub fn backend_label(&self) -> &str {
        &self.backend_label
    }

    fn create_inner(
        path: &Path,
        config: EncoderConfig,
        enable_hardware: bool,
    ) -> Result<Self, EncoderError> {
        ensure_com().map_err(EncoderError::MediaFoundation)?;
        let path_wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        unsafe {
            let mut session = MfSession::start()?;
            let attrs = if enable_hardware {
                let mut a: Option<IMFAttributes> = None;
                MFCreateAttributes(&mut a, 1).map_err(mf_err("MFCreateAttributes"))?;
                let a = a.ok_or_else(|| {
                    EncoderError::MediaFoundation("MFCreateAttributes returned none".into())
                })?;
                a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)
                    .map_err(mf_err("enable hardware transforms"))?;
                Some(a)
            } else {
                None
            };
            let writer = MFCreateSinkWriterFromURL(
                PCWSTR::from_raw(path_wide.as_ptr()),
                None,
                attrs.as_ref(),
            )
            .map_err(mf_err("MFCreateSinkWriterFromURL"))?;

            let output = MFCreateMediaType().map_err(mf_err("MFCreateMediaType"))?;
            output
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .map_err(mf_err("major type"))?;
            output
                .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)
                .map_err(mf_err("H.264 subtype"))?;
            output
                .SetUINT32(&MF_MT_AVG_BITRATE, config.bitrate_bps)
                .map_err(mf_err("bitrate"))?;
            output
                .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
                .map_err(mf_err("interlace"))?;
            output
                .SetUINT64(&MF_MT_FRAME_SIZE, packed_pair(config.width, config.height))
                .map_err(mf_err("frame size"))?;
            output
                .SetUINT64(&MF_MT_FRAME_RATE, packed_pair(config.fps, 1))
                .map_err(mf_err("frame rate"))?;
            output
                .SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, packed_pair(1, 1))
                .map_err(mf_err("pixel aspect"))?;
            output
                .SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Base.0 as u32)
                .map_err(mf_err("profile"))?;
            let stream = writer.AddStream(&output).map_err(mf_err("AddStream"))?;

            let input = MFCreateMediaType().map_err(mf_err("MFCreateMediaType"))?;
            input
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .map_err(mf_err("major type"))?;
            input
                .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)
                .map_err(mf_err("NV12 subtype"))?;
            input
                .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
                .map_err(mf_err("interlace"))?;
            input
                .SetUINT64(&MF_MT_FRAME_SIZE, packed_pair(config.width, config.height))
                .map_err(mf_err("frame size"))?;
            input
                .SetUINT64(&MF_MT_FRAME_RATE, packed_pair(config.fps, 1))
                .map_err(mf_err("frame rate"))?;
            input
                .SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, packed_pair(1, 1))
                .map_err(mf_err("pixel aspect"))?;
            input
                .SetUINT32(&MF_MT_ALL_SAMPLES_INDEPENDENT, 1)
                .map_err(mf_err("independent samples"))?;
            writer
                .SetInputMediaType(stream, &input, None)
                .map_err(mf_err("SetInputMediaType"))?;

            set_gop(&writer, stream, config.gop_frames())?;
            writer.BeginWriting().map_err(mf_err("BeginWriting"))?;
            let (is_hardware, backend_label) =
                probe_encoder_backend(&writer, stream, enable_hardware);
            session.disarm();
            Ok(WinMfEncoder {
                writer: Some(writer),
                stream,
                config,
                frames: 0,
                last_pts_us: None,
                is_hardware,
                backend_label,
            })
        }
    }
}

/// Best-effort inspection of the selected encoder MFT. Never fails creation.
fn probe_encoder_backend(
    writer: &IMFSinkWriter,
    stream: u32,
    requested_hw: bool,
) -> (bool, String) {
    let fallback_label = if requested_hw {
        "mf-hw-requested"
    } else {
        "mf-software"
    };
    let mut raw: *mut core::ffi::c_void = std::ptr::null_mut();
    let mft_res = unsafe {
        writer.GetServiceForStream(stream, &GUID::zeroed(), &IMFTransform::IID, &mut raw)
    };
    if mft_res.is_err() || raw.is_null() {
        return (requested_hw, fallback_label.to_string());
    }
    let mft: IMFTransform = unsafe { Interface::from_raw(raw as *mut _) };
    let Ok(attrs) = (unsafe { mft.GetAttributes() }) else {
        return (requested_hw, fallback_label.to_string());
    };
    let friendly_guid = GUID::from_u128(0x314f_fbae_5b41_4c95_9c19_4e7d_586f_ace3);
    let name = unsafe { attrs.GetStringLength(&friendly_guid) }
        .ok()
        .and_then(|len| {
            let mut buf = vec![0u16; len as usize + 1];
            unsafe { attrs.GetString(&friendly_guid, &mut buf, None) }.ok()?;
            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            let s = String::from_utf16_lossy(&buf[..end]);
            (!s.is_empty()).then_some(s)
        });
    let is_async = unsafe { attrs.GetUINT32(&MF_TRANSFORM_ASYNC) }.is_ok_and(|v| v != 0);
    let d3d11_aware = unsafe { attrs.GetUINT32(&MF_SA_D3D11_AWARE) }.is_ok_and(|v| v != 0);
    let is_hw = requested_hw
        && (is_async
            || d3d11_aware
            || name.as_deref().is_some_and(|n| {
                let l = n.to_ascii_lowercase();
                l.contains("amd")
                    || l.contains("nvidia")
                    || l.contains("intel")
                    || l.contains("hardware")
                    || l.contains("nvenc")
                    || l.contains("qsv")
            }));
    let display = name.unwrap_or_else(|| fallback_label.to_string());
    (
        is_hw,
        format!("{display} (async={is_async}, d3d11={d3d11_aware})"),
    )
}

/// Asks the encoder for a GOP of at most `gop_frames` (one second of frames).
/// The VARIANT is filled by hand: windows-rs 0.62 ships no `From<u32>` for it.
fn set_gop(writer: &IMFSinkWriter, stream: u32, gop_frames: u32) -> Result<(), EncoderError> {
    let mut raw: *mut core::ffi::c_void = std::ptr::null_mut();
    let mut inner = VARIANT_0_0 {
        vt: VT_UI4,
        ..Default::default()
    };
    unsafe {
        inner.Anonymous.ulVal = gop_frames;
        let mut value = VARIANT::default();
        value.Anonymous.Anonymous = core::mem::ManuallyDrop::new(inner);
        writer
            .GetServiceForStream(stream, &GUID::zeroed(), &ICodecAPI::IID, &mut raw)
            .map_err(mf_err("GetServiceForStream(ICodecAPI)"))?;
        let api: ICodecAPI = Interface::from_raw(raw as *mut _);
        api.SetValue(&CODECAPI_AVEncMPVGOPSize, &value)
            .map_err(mf_err("CODECAPI_AVEncMPVGOPSize"))
    }
}

impl VideoEncoder for WinMfEncoder {
    fn write_frame(&mut self, pts_us: i64, nv12: &[u8]) -> Result<(), EncoderError> {
        check_frame(&self.config, self.frames, self.last_pts_us, pts_us, nv12)?;
        let writer = self
            .writer
            .as_ref()
            .ok_or_else(|| EncoderError::MediaFoundation("encoder already finalized".into()))?;
        unsafe {
            let buffer =
                MFCreateMemoryBuffer(nv12.len() as u32).map_err(mf_err("MFCreateMemoryBuffer"))?;
            let mut data: *mut u8 = std::ptr::null_mut();
            buffer
                .Lock(&mut data, None, None)
                .map_err(mf_err("buffer lock"))?;
            std::ptr::copy_nonoverlapping(nv12.as_ptr(), data, nv12.len());
            buffer.Unlock().map_err(mf_err("buffer unlock"))?;
            buffer
                .SetCurrentLength(nv12.len() as u32)
                .map_err(mf_err("SetCurrentLength"))?;

            let sample = MFCreateSample().map_err(mf_err("MFCreateSample"))?;
            sample.AddBuffer(&buffer).map_err(mf_err("AddBuffer"))?;
            sample
                .SetSampleTime(pts_us * 10)
                .map_err(mf_err("SetSampleTime"))?;
            // Media Foundation counts time in 100ns units: one frame = 10_000_000 / fps.
            sample
                .SetSampleDuration(10_000_000 / i64::from(self.config.fps))
                .map_err(mf_err("SetSampleDuration"))?;
            writer
                .WriteSample(self.stream, &sample)
                .map_err(mf_err("WriteSample"))?;
        }
        self.last_pts_us = Some(pts_us);
        self.frames += 1;
        Ok(())
    }

    fn finalize(mut self: Box<Self>) -> Result<(), EncoderError> {
        let writer = self
            .writer
            .take()
            .ok_or_else(|| EncoderError::MediaFoundation("encoder already finalized".into()))?;
        unsafe {
            writer.Finalize().map_err(mf_err("Finalize"))?;
            MFShutdown().map_err(mf_err("MFShutdown"))?;
        }
        Ok(())
    }
}

impl Drop for WinMfEncoder {
    fn drop(&mut self) {
        // Finalize was not called (for example, a frame failed): still release MF.
        if self.writer.take().is_some() {
            unsafe {
                let _ = MFShutdown();
            }
        }
    }
}

/// Parses the top-level ISO BMFF boxes of an MP4 file: `(type, offset, size)` in order.
pub fn mp4_top_level_boxes(bytes: &[u8]) -> Vec<([u8; 4], usize, u32)> {
    let mut boxes = Vec::new();
    let mut offset = 0usize;
    while offset + 8 <= bytes.len() {
        let size = u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap_or([0; 4]));
        let kind: [u8; 4] = bytes[offset + 4..offset + 8].try_into().unwrap_or([0; 4]);
        if size < 8 || offset + size as usize > bytes.len() {
            break;
        }
        boxes.push((kind, offset, size));
        offset += size as usize;
    }
    boxes
}

/// Presentation duration declared by the `mvhd` box, in seconds (v0 and v1 boxes).
pub fn mp4_duration_seconds(bytes: &[u8]) -> Option<f64> {
    fn child_boxes(bytes: &[u8], start: usize, end: usize) -> Option<Vec<([u8; 4], usize, u32)>> {
        let mut out = Vec::new();
        let mut offset = start;
        while offset + 8 <= end {
            let size = u32::from_be_bytes(bytes[offset..offset + 4].try_into().ok()?);
            let kind: [u8; 4] = bytes[offset + 4..offset + 8].try_into().ok()?;
            if size < 8 || offset + size as usize > end {
                break;
            }
            out.push((kind, offset, size));
            offset += size as usize;
        }
        Some(out)
    }
    let (_, moov, size) = mp4_top_level_boxes(bytes)
        .into_iter()
        .find(|(k, _, _)| k == b"moov")?;
    let (_, mvhd, _) = child_boxes(bytes, moov + 8, moov + size as usize)?
        .into_iter()
        .find(|(k, _, _)| k == b"mvhd")?;
    let be = |range: std::ops::Range<usize>| -> Option<u64> {
        let v = bytes.get(range)?;
        match v.len() {
            4 => Some(u64::from(u32::from_be_bytes(v.try_into().ok()?))),
            8 => Some(u64::from_be_bytes(v.try_into().ok()?)),
            _ => None,
        }
    };
    let version = *bytes.get(mvhd + 8)?;
    let (timescale, duration) = if version == 1 {
        (be(mvhd + 28..mvhd + 32)?, be(mvhd + 32..mvhd + 40)?)
    } else {
        (be(mvhd + 20..mvhd + 24)?, be(mvhd + 24..mvhd + 28)?)
    };
    (timescale > 0).then(|| duration as f64 / timescale as f64)
}
