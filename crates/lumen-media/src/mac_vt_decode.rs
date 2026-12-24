//! macOS VideoToolbox NV12 BT.709 decoder and AVFoundation lossless passthrough
//! MP4 remuxer (split from [`crate::mac_vt`] to keep every source file `<= 400` lines).

#![cfg(target_os = "macos")]

use std::ffi::{CString, c_char, c_int, c_void};
use std::path::{Path, PathBuf};

use crate::decoder::{DecodedFrame, DecoderError, DecoderInfo, FrameDecoder};
use crate::mac_vt::{ERR_CAP, c_err_string, path_to_cstring};
use crate::remux::{Mp4Remuxer, RemuxError, RemuxReport, temp_mp4_path};

unsafe extern "C" {
    fn lumen_vt_decoder_open(
        path_utf8: *const c_char,
        out_width: *mut u32,
        out_height: *mut u32,
        out_duration_us: *mut i64,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> *mut c_void;
    fn lumen_vt_decoder_read_next(
        handle: *mut c_void,
        out_pts_us: *mut i64,
        y_dst: *mut u8,
        y_cap: usize,
        uv_dst: *mut u8,
        uv_cap: usize,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn lumen_vt_decoder_seek_and_read(
        handle: *mut c_void,
        target_us: i64,
        out_pts_us: *mut i64,
        y_dst: *mut u8,
        y_cap: usize,
        uv_dst: *mut u8,
        uv_cap: usize,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn lumen_vt_decoder_destroy(handle: *mut c_void);

    fn lumen_avf_remux_concat(
        paths_utf8: *const *const c_char,
        path_count: usize,
        out_path_utf8: *const c_char,
        out_duration_us: *mut i64,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> c_int;
}

/// Hardware NV12 BT.709 decoder backed by macOS `AVAssetReader` + VideoToolbox.
pub struct MacVtDecoder {
    handle: *mut c_void,
    info: DecoderInfo,
}

// SAFETY: `MacVtDecoder` owns an exclusive `AVAssetReader` instance driven by a single worker thread.
unsafe impl Send for MacVtDecoder {}

impl MacVtDecoder {
    pub fn open(path: &Path) -> Result<Self, DecoderError> {
        let c_path = path_to_cstring(path).map_err(DecoderError::MediaFoundation)?;
        let mut width = 0_u32;
        let mut height = 0_u32;
        let mut duration_us = 0_i64;
        let mut err = [0 as c_char; ERR_CAP];
        let handle = unsafe {
            lumen_vt_decoder_open(
                c_path.as_ptr(),
                &mut width,
                &mut height,
                &mut duration_us,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        if handle.is_null() {
            return Err(DecoderError::MediaFoundation(format!(
                "videotoolbox open {}: {}",
                path.display(),
                c_err_string(&err)
            )));
        }
        validate_decoded_geometry(width, height)?;
        Ok(Self {
            handle,
            info: DecoderInfo {
                width,
                height,
                duration_us,
            },
        })
    }

    fn alloc_frame_buffers(&self) -> Result<(Vec<u8>, Vec<u8>), DecoderError> {
        let w = usize::try_from(self.info.width)
            .map_err(|_| DecoderError::MediaFoundation("width overflow".into()))?;
        let h = usize::try_from(self.info.height)
            .map_err(|_| DecoderError::MediaFoundation("height overflow".into()))?;
        let y_len = w
            .checked_mul(h)
            .ok_or_else(|| DecoderError::MediaFoundation("luma size overflow".into()))?;
        let uv_len = w
            .checked_mul(h / 2)
            .ok_or_else(|| DecoderError::MediaFoundation("chroma size overflow".into()))?;
        Ok((vec![0_u8; y_len], vec![0_u8; uv_len]))
    }
}

/// NV12 planes need even, non-degenerate dimensions; a malformed file reporting
/// odd or sub-2 sizes would otherwise truncate the chroma plane.
pub(crate) fn validate_decoded_geometry(width: u32, height: u32) -> Result<(), DecoderError> {
    if width < 2 || height < 2 || width % 2 != 0 || height % 2 != 0 {
        return Err(DecoderError::MediaFoundation(format!(
            "unsupported video geometry {width}x{height} (must be even and >= 2)"
        )));
    }
    Ok(())
}

impl Drop for MacVtDecoder {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe { lumen_vt_decoder_destroy(self.handle) };
            self.handle = std::ptr::null_mut();
        }
    }
}

impl FrameDecoder for MacVtDecoder {
    fn info(&self) -> &DecoderInfo {
        &self.info
    }

    fn seek_and_read(&mut self, t_us: i64) -> Result<DecodedFrame, DecoderError> {
        let (mut y, mut uv) = self.alloc_frame_buffers()?;
        let mut pts_us = 0_i64;
        let mut err = [0 as c_char; ERR_CAP];
        let rc = unsafe {
            lumen_vt_decoder_seek_and_read(
                self.handle,
                t_us,
                &mut pts_us,
                y.as_mut_ptr(),
                y.len(),
                uv.as_mut_ptr(),
                uv.len(),
                err.as_mut_ptr(),
                err.len(),
            )
        };
        if rc == 1 {
            Ok(DecodedFrame {
                width: self.info.width,
                height: self.info.height,
                y,
                y_stride: self.info.width,
                uv,
                uv_stride: self.info.width,
                pts_us,
            })
        } else if rc == 0 {
            Err(DecoderError::MediaFoundation(format!(
                "videotoolbox seek({t_us}us) reached EOF"
            )))
        } else {
            Err(DecoderError::MediaFoundation(format!(
                "videotoolbox seek({t_us}us): {}",
                c_err_string(&err)
            )))
        }
    }

    fn read_sequential(&mut self) -> Result<Option<DecodedFrame>, DecoderError> {
        let (mut y, mut uv) = self.alloc_frame_buffers()?;
        let mut pts_us = 0_i64;
        let mut err = [0 as c_char; ERR_CAP];
        let rc = unsafe {
            lumen_vt_decoder_read_next(
                self.handle,
                &mut pts_us,
                y.as_mut_ptr(),
                y.len(),
                uv.as_mut_ptr(),
                uv.len(),
                err.as_mut_ptr(),
                err.len(),
            )
        };
        match rc {
            1 => Ok(Some(DecodedFrame {
                width: self.info.width,
                height: self.info.height,
                y,
                y_stride: self.info.width,
                uv,
                uv_stride: self.info.width,
                pts_us,
            })),
            0 => Ok(None),
            _ => Err(DecoderError::MediaFoundation(format!(
                "videotoolbox read_next: {}",
                c_err_string(&err)
            ))),
        }
    }
}

/// Lossless stream-copy MP4 concatenator backed by macOS `AVMutableComposition`
/// + `AVAssetExportPresetPassthrough`.
#[derive(Debug, Default, Clone, Copy)]
pub struct MacAvfRemuxer;

impl Mp4Remuxer for MacAvfRemuxer {
    fn backend_name(&self) -> &'static str {
        "avfoundation-passthrough"
    }

    fn concat_stream_copy(
        &self,
        segments: &[PathBuf],
        out: &Path,
    ) -> Result<RemuxReport, RemuxError> {
        if segments.is_empty() {
            return Err(RemuxError::EmptyInput);
        }
        if let Some(parent) = out.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = temp_mp4_path(out, "avf-remux");

        let c_paths: Vec<CString> = segments
            .iter()
            .map(|p| path_to_cstring(p).map_err(RemuxError::MediaFoundation))
            .collect::<Result<_, _>>()?;
        let ptrs: Vec<*const c_char> = c_paths.iter().map(|s| s.as_ptr()).collect();
        let c_tmp = path_to_cstring(&tmp).map_err(RemuxError::MediaFoundation)?;

        let mut duration_us = 0_i64;
        let mut err = [0 as c_char; ERR_CAP];
        let rc = unsafe {
            lumen_avf_remux_concat(
                ptrs.as_ptr(),
                ptrs.len(),
                c_tmp.as_ptr(),
                &mut duration_us,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        if rc != 0 {
            let _ = std::fs::remove_file(&tmp);
            let msg = c_err_string(&err);
            return Err(RemuxError::MediaFoundation(format!(
                "avfoundation remux: {msg}"
            )));
        }

        if let Err(e) = std::fs::rename(&tmp, out) {
            let _ = std::fs::remove_file(&tmp);
            return Err(RemuxError::Io(e));
        }

        Ok(RemuxReport {
            out: out.to_path_buf(),
            segments_merged: segments.len(),
            samples_copied: segments.len() as u64,
            duration_us,
            backend: self.backend_name(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odd_or_degenerate_geometry_is_rejected() {
        assert!(validate_decoded_geometry(320, 240).is_ok());
        assert!(validate_decoded_geometry(321, 240).is_err());
        assert!(validate_decoded_geometry(320, 0).is_err());
        assert!(validate_decoded_geometry(1, 1).is_err());
    }
}
