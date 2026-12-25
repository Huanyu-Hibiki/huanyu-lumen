//! macOS VideoToolbox / AVFoundation hardware H.264+AAC encoder (M3-2 slice ②).
//!
//! Thin safe Rust wrapper over `src/mac_vt_bridge.m` (Objective-C ARC, Apple OS
//! frameworks only — zero GPL/external codec dependencies). Decoder and
//! passthrough remuxer live in [`crate::mac_vt_decode`].

#![cfg(target_os = "macos")]

use std::ffi::{CString, c_char, c_int, c_void};
use std::path::Path;

use crate::encoder::{AudioEncoderConfig, EncoderConfig, EncoderError, VideoEncoder, check_frame};

pub use crate::mac_vt_decode::{MacAvfRemuxer, MacVtDecoder};

pub(crate) const ERR_CAP: usize = 512;

unsafe extern "C" {
    fn lumen_vt_encoder_create(
        path_utf8: *const c_char,
        width: u32,
        height: u32,
        fps: u32,
        bitrate_bps: u32,
        has_audio: c_int,
        audio_sample_rate: u32,
        audio_channels: u16,
        audio_bitrate_bps: u32,
        realtime: c_int,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> *mut c_void;
    fn lumen_vt_encoder_write_frame(
        handle: *mut c_void,
        pts_us: i64,
        nv12: *const u8,
        nv12_len: usize,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn lumen_vt_encoder_write_audio(
        handle: *mut c_void,
        pts_us: i64,
        pcm_s16: *const i16,
        sample_count: usize,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn lumen_vt_encoder_video_ready(handle: *mut c_void) -> c_int;
    fn lumen_vt_encoder_audio_ready(handle: *mut c_void) -> c_int;
    fn lumen_vt_encoder_finish_audio(
        handle: *mut c_void,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn lumen_vt_encoder_finalize(
        handle: *mut c_void,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn lumen_vt_encoder_destroy(handle: *mut c_void);
}

pub(crate) fn c_err_string(buf: &[c_char]) -> String {
    let nul = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let bytes: Vec<u8> = buf[..nul].iter().map(|&c| c as u8).collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

pub(crate) fn path_to_cstring(path: &Path) -> Result<CString, String> {
    let s = path
        .to_str()
        .ok_or_else(|| format!("non-UTF-8 path: {}", path.display()))?;
    CString::new(s).map_err(|_| format!("path contains interior NUL: {}", path.display()))
}

/// Hardware H.264 (+ optional AAC-LC) MP4 encoder backed by macOS VideoToolbox.
pub struct MacVtEncoder {
    handle: *mut c_void,
    config: EncoderConfig,
    realtime: bool,
    dropped: u32,
    audio_config: Option<AudioEncoderConfig>,
    frames: u64,
    last_pts_us: Option<i64>,
}

// SAFETY: `MacVtEncoder` owns an exclusive `AVAssetWriter` session used from one thread at a time.
unsafe impl Send for MacVtEncoder {}

impl MacVtEncoder {
    pub fn create(path: &Path, config: EncoderConfig) -> Result<Self, EncoderError> {
        Self::create_with_audio(path, config, None)
    }

    /// Whether this encoder is allowed to drop samples that fall behind (live capture).
    pub fn is_realtime(&self) -> bool {
        self.realtime
    }

    /// Samples the writer dropped because it fell behind (`realtime` only).
    pub fn dropped_frames(&self) -> u32 {
        self.dropped
    }

    /// Live-capture encoder: the writer may drop samples that fall behind.
    pub fn create_with_audio(
        path: &Path,
        config: EncoderConfig,
        audio: Option<AudioEncoderConfig>,
    ) -> Result<Self, EncoderError> {
        Self::create_with_usage(path, config, audio, true)
    }

    /// `realtime = false` (offline export) makes the writer keep every sample.
    pub fn create_with_usage(
        path: &Path,
        config: EncoderConfig,
        audio: Option<AudioEncoderConfig>,
        realtime: bool,
    ) -> Result<Self, EncoderError> {
        config.validate_video()?;
        if let Some(a) = audio {
            a.validate()?;
        }
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| EncoderError::Io(e.to_string()))?;
        }
        let c_path = path_to_cstring(path).map_err(EncoderError::Io)?;
        let (has_audio, sample_rate, channels, audio_bitrate) = match audio {
            Some(a) => (1, a.sample_rate, a.channels, a.bitrate_bps),
            None => (0, 0, 0, 0),
        };
        let mut err = [0 as c_char; ERR_CAP];
        let handle = unsafe {
            lumen_vt_encoder_create(
                c_path.as_ptr(),
                config.width,
                config.height,
                config.fps,
                config.bitrate_bps,
                has_audio,
                sample_rate,
                channels,
                audio_bitrate,
                c_int::from(realtime),
                err.as_mut_ptr(),
                err.len(),
            )
        };
        if handle.is_null() {
            return Err(EncoderError::MediaFoundation(format!(
                "videotoolbox create: {}",
                c_err_string(&err)
            )));
        }
        Ok(Self {
            handle,
            realtime,
            dropped: 0,
            config,
            audio_config: audio,
            frames: 0,
            last_pts_us: None,
        })
    }
}

impl Drop for MacVtEncoder {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe { lumen_vt_encoder_destroy(self.handle) };
            self.handle = std::ptr::null_mut();
        }
    }
}

impl VideoEncoder for MacVtEncoder {
    fn write_frame(&mut self, pts_us: i64, nv12: &[u8]) -> Result<(), EncoderError> {
        check_frame(&self.config, self.frames, self.last_pts_us, pts_us, nv12)?;
        if self.handle.is_null() {
            return Err(EncoderError::MediaFoundation(
                "videotoolbox encoder already finalized".into(),
            ));
        }
        let mut err = [0 as c_char; ERR_CAP];
        let rc = unsafe {
            lumen_vt_encoder_write_frame(
                self.handle,
                pts_us,
                nv12.as_ptr(),
                nv12.len(),
                err.as_mut_ptr(),
                err.len(),
            )
        };
        if rc == 2 {
            self.dropped += 1; // live capture: writer behind, sample dropped
            return Ok(());
        }
        if rc != 0 {
            return Err(EncoderError::MediaFoundation(format!(
                "videotoolbox write_frame: {}",
                c_err_string(&err)
            )));
        }
        self.last_pts_us = Some(pts_us);
        self.frames += 1;
        Ok(())
    }

    fn write_audio_pcm_s16(&mut self, pts_us: i64, pcm_s16: &[i16]) -> Result<(), EncoderError> {
        if pts_us < 0 {
            return Err(EncoderError::MediaFoundation(format!(
                "negative audio PTS: {pts_us}us"
            )));
        }
        if self.audio_config.is_none() {
            return Err(EncoderError::MediaFoundation(
                "videotoolbox audio stream not enabled".into(),
            ));
        }
        if self.handle.is_null() {
            return Err(EncoderError::MediaFoundation(
                "videotoolbox encoder already finalized".into(),
            ));
        }
        let mut err = [0 as c_char; ERR_CAP];
        let rc = unsafe {
            lumen_vt_encoder_write_audio(
                self.handle,
                pts_us,
                pcm_s16.as_ptr(),
                pcm_s16.len(),
                err.as_mut_ptr(),
                err.len(),
            )
        };
        if rc == 2 {
            self.dropped += 1; // live capture: writer behind, sample dropped
            return Ok(());
        }
        if rc != 0 {
            return Err(EncoderError::MediaFoundation(format!(
                "videotoolbox write_audio: {}",
                c_err_string(&err)
            )));
        }
        Ok(())
    }

    fn video_ready(&self) -> bool {
        !self.handle.is_null() && unsafe { lumen_vt_encoder_video_ready(self.handle) != 0 }
    }

    fn audio_ready(&self) -> bool {
        !self.handle.is_null() && unsafe { lumen_vt_encoder_audio_ready(self.handle) != 0 }
    }

    fn finish_audio(&mut self) -> Result<(), EncoderError> {
        if self.handle.is_null() {
            return Ok(());
        }
        let mut err = [0 as c_char; ERR_CAP];
        let rc = unsafe { lumen_vt_encoder_finish_audio(self.handle, err.as_mut_ptr(), err.len()) };
        if rc != 0 {
            return Err(EncoderError::MediaFoundation(format!(
                "videotoolbox finish_audio: {}",
                c_err_string(&err)
            )));
        }
        Ok(())
    }

    fn backend_label(&self) -> &str {
        "videotoolbox-h264"
    }

    fn finalize(mut self: Box<Self>) -> Result<(), EncoderError> {
        let handle = std::mem::replace(&mut self.handle, std::ptr::null_mut());
        if handle.is_null() {
            return Err(EncoderError::MediaFoundation(
                "videotoolbox encoder already finalized".into(),
            ));
        }
        let mut err = [0 as c_char; ERR_CAP];
        let rc = unsafe { lumen_vt_encoder_finalize(handle, err.as_mut_ptr(), err.len()) };
        if rc != 0 {
            return Err(EncoderError::MediaFoundation(format!(
                "videotoolbox finalize: {}",
                c_err_string(&err)
            )));
        }
        Ok(())
    }
}
