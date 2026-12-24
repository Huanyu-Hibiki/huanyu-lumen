//! Lossless MP4 stream-copy remux seam (`Mp4Remuxer`, M3-1 slice ④).
//!
//! Two adapters:
//! - [`MfStreamCopyRemuxer`] (Windows default): native Media Foundation H.264
//!   passthrough (`IMFSourceReader` native stream → `IMFSinkWriter`) into a
//!   normal non-fragmented MP4 (`ftyp` + `mdat` + `moov`) with zero re-encoding.
//! - [`LgplFfmpegRemuxer`]: optional external FFmpeg concat adapter guarded by
//!   [`verify_lgpl_buildconf`] (decision L3: zero GPL/nonfree/libx264/libx265).

use std::path::{Path, PathBuf};
use std::process::Command;

use thiserror::Error;

const BANNED_FFMPEG_TOKENS: [&str; 4] = ["--enable-gpl", "--enable-nonfree", "libx264", "libx265"];

#[derive(Debug, Error)]
pub enum RemuxError {
    #[error("no input segments to remux")]
    EmptyInput,
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("media foundation remux: {0}")]
    MediaFoundation(String),
    #[error("ffmpeg binary rejected by LGPL gate: enabled `{token}`")]
    NonLgplFfmpeg { token: &'static str },
    #[error("ffmpeg remux: {0}")]
    Ffmpeg(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemuxReport {
    pub out: PathBuf,
    pub segments_merged: usize,
    pub samples_copied: u64,
    pub duration_us: i64,
    pub backend: &'static str,
}

/// Concatenates one or more MP4 segments into a single MP4 without re-encoding.
pub trait Mp4Remuxer {
    fn backend_name(&self) -> &'static str;
    fn concat_stream_copy(
        &self,
        segments: &[PathBuf],
        out: &Path,
    ) -> Result<RemuxReport, RemuxError>;
}

/// Validates `ffmpeg -buildconf` output against the strict-LGPL allowlist (decision L3).
pub fn verify_lgpl_buildconf(buildconf: &str) -> Result<(), RemuxError> {
    for line in buildconf.lines() {
        let enabled_only = strip_disable_flags(line);
        for token in BANNED_FFMPEG_TOKENS {
            if enabled_only.contains(token) {
                return Err(RemuxError::NonLgplFfmpeg { token });
            }
        }
    }
    Ok(())
}

fn strip_disable_flags(line: &str) -> String {
    let mut rest = line;
    let mut kept = String::new();
    while let Some(pos) = rest.find("--disable-") {
        kept.push_str(&rest[..pos]);
        let tail = &rest[pos..];
        let end = tail.find(char::is_whitespace).unwrap_or(tail.len());
        rest = &tail[end..];
    }
    kept.push_str(rest);
    kept
}

pub(crate) fn temp_mp4_path(out: &Path, tag: &str) -> PathBuf {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let stem = out.file_stem().and_then(|s| s.to_str()).unwrap_or("output");
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    out.with_file_name(format!("{stem}.{tag}-{}-{seq}.mp4", std::process::id()))
}

/// Optional strict-LGPL dynamic FFmpeg concat remuxer (`-c copy -movflags +faststart`).
pub struct LgplFfmpegRemuxer {
    binary: PathBuf,
}

impl LgplFfmpegRemuxer {
    pub fn new(binary: impl Into<PathBuf>) -> Self {
        Self {
            binary: binary.into(),
        }
    }
}

impl Mp4Remuxer for LgplFfmpegRemuxer {
    fn backend_name(&self) -> &'static str {
        "lgpl-ffmpeg"
    }

    fn concat_stream_copy(
        &self,
        segments: &[PathBuf],
        out: &Path,
    ) -> Result<RemuxReport, RemuxError> {
        if segments.is_empty() {
            return Err(RemuxError::EmptyInput);
        }
        let conf = Command::new(&self.binary).arg("-buildconf").output()?;
        if !conf.status.success() {
            return Err(RemuxError::Ffmpeg(format!(
                "buildconf failed: {}",
                String::from_utf8_lossy(&conf.stderr)
            )));
        }
        let text = format!(
            "{}\n{}",
            String::from_utf8_lossy(&conf.stdout),
            String::from_utf8_lossy(&conf.stderr)
        );
        verify_lgpl_buildconf(&text)?;

        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = temp_mp4_path(out, "ffremux");
        let list = tmp.with_extension("txt");
        let mut body = String::new();
        for seg in segments {
            let escaped = seg
                .to_string_lossy()
                .replace('\\', "/")
                .replace('\'', "'\\''");
            body.push_str(&format!("file '{escaped}'\n"));
        }
        std::fs::write(&list, body)?;

        let run = Command::new(&self.binary)
            .args(["-y", "-f", "concat", "-safe", "0", "-i"])
            .arg(&list)
            .args(["-c", "copy", "-movflags", "+faststart"])
            .arg(&tmp)
            .output();
        let _ = std::fs::remove_file(&list);
        let output = match run {
            Ok(o) => o,
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                return Err(RemuxError::Io(e));
            }
        };
        if !output.status.success() {
            let _ = std::fs::remove_file(&tmp);
            return Err(RemuxError::Ffmpeg(
                String::from_utf8_lossy(&output.stderr).into_owned(),
            ));
        }
        if let Err(e) = std::fs::rename(&tmp, out) {
            let _ = std::fs::remove_file(&tmp);
            return Err(RemuxError::Io(e));
        }
        let duration_us = crate::mp4_inspect::mp4_duration_seconds_file(out)
            .map(|s| (s * 1_000_000.0).round() as i64)
            .unwrap_or(0);
        Ok(RemuxReport {
            out: out.to_path_buf(),
            segments_merged: segments.len(),
            samples_copied: 0,
            duration_us,
            backend: self.backend_name(),
        })
    }
}

/// Default Windows lossless remuxer: Media Foundation compressed H.264 stream copy.
#[cfg(windows)]
pub struct MfStreamCopyRemuxer;

#[cfg(windows)]
impl Mp4Remuxer for MfStreamCopyRemuxer {
    fn backend_name(&self) -> &'static str {
        "mf-stream-copy"
    }

    fn concat_stream_copy(
        &self,
        segments: &[PathBuf],
        out: &Path,
    ) -> Result<RemuxReport, RemuxError> {
        if segments.is_empty() {
            return Err(RemuxError::EmptyInput);
        }
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = temp_mp4_path(out, "remux");
        let res = mf_concat_inner(segments, &tmp);
        let (samples_copied, duration_us) = match res {
            Ok(v) => v,
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                return Err(e);
            }
        };
        if let Err(e) = std::fs::rename(&tmp, out) {
            let _ = std::fs::remove_file(&tmp);
            return Err(RemuxError::Io(e));
        }
        Ok(RemuxReport {
            out: out.to_path_buf(),
            segments_merged: segments.len(),
            samples_copied,
            duration_us,
            backend: self.backend_name(),
        })
    }
}

#[cfg(windows)]
fn mf_concat_inner(segments: &[PathBuf], tmp: &Path) -> Result<(u64, i64), RemuxError> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Media::MediaFoundation::*;
    use windows::core::PCWSTR;

    let err = |ctx: &'static str| {
        move |e: windows::core::Error| RemuxError::MediaFoundation(format!("{ctx}: {e}"))
    };
    let open_reader = |path: &Path| -> Result<IMFSourceReader, RemuxError> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        unsafe {
            let reader = MFCreateSourceReaderFromURL(PCWSTR::from_raw(wide.as_ptr()), None)
                .map_err(err("MFCreateSourceReaderFromURL"))?;
            reader
                .SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)
                .map_err(err("deselect all streams"))?;
            reader
                .SetStreamSelection(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32, true)
                .map_err(err("select video stream"))?;
            Ok(reader)
        }
    };

    crate::mf::ensure_com().map_err(RemuxError::MediaFoundation)?;
    let mf_session = crate::mf::MfSession::start().map_err(RemuxError::MediaFoundation)?;
    let outcome = (|| -> Result<(u64, i64), RemuxError> {
        let first_reader = open_reader(&segments[0])?;
        let (native_type, default_dur_100ns) = unsafe {
            let mt = first_reader
                .GetNativeMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32, 0)
                .map_err(err("GetNativeMediaType"))?;
            let dur = mt
                .GetUINT64(&MF_MT_FRAME_RATE)
                .ok()
                .and_then(|packed| {
                    let num = (packed >> 32) as i64;
                    let den = (packed & 0xffff_ffff) as i64;
                    (num > 0 && den > 0).then(|| (10_000_000 * den) / num)
                })
                .unwrap_or(333_333);
            (mt, dur)
        };

        let tmp_wide: Vec<u16> = tmp.as_os_str().encode_wide().chain(Some(0)).collect();
        let (writer, stream) = unsafe {
            let mut attrs: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attrs, 1).map_err(err("MFCreateAttributes"))?;
            let attrs = attrs.ok_or_else(|| {
                RemuxError::MediaFoundation("MFCreateAttributes returned none".into())
            })?;
            attrs
                .SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)
                .map_err(err("set MPEG4 container"))?;
            let writer =
                MFCreateSinkWriterFromURL(PCWSTR::from_raw(tmp_wide.as_ptr()), None, Some(&attrs))
                    .map_err(err("MFCreateSinkWriterFromURL"))?;
            let stream = writer.AddStream(&native_type).map_err(err("AddStream"))?;
            writer
                .SetInputMediaType(stream, &native_type, None)
                .map_err(err("SetInputMediaType"))?;
            writer.BeginWriting().map_err(err("BeginWriting"))?;
            (writer, stream)
        };

        let mut offset_100ns = 0_i64;
        let mut last_pts_100ns: Option<i64> = None;
        let mut last_dur_100ns = default_dur_100ns;
        let mut samples_copied = 0_u64;
        let mut first_opt = Some(first_reader);

        for seg in segments {
            let reader = match first_opt.take() {
                Some(r) => r,
                None => open_reader(seg)?,
            };
            let mut seg_base_100ns: Option<i64> = None;
            loop {
                let mut actual_stream = 0_u32;
                let mut flags = 0_u32;
                let mut timestamp = 0_i64;
                let mut sample: Option<IMFSample> = None;
                unsafe {
                    reader
                        .ReadSample(
                            MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
                            0,
                            Some(&mut actual_stream),
                            Some(&mut flags),
                            Some(&mut timestamp),
                            Some(&mut sample),
                        )
                        .map_err(err("ReadSample"))?;
                }
                if flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
                    break;
                }
                let Some(sample) = sample else { continue };
                unsafe {
                    let raw_pts = sample.GetSampleTime().unwrap_or(timestamp);
                    let raw_dur = sample.GetSampleDuration().unwrap_or(default_dur_100ns);
                    let base = *seg_base_100ns.get_or_insert(raw_pts);
                    let mut pts = offset_100ns + (raw_pts - base).max(0);
                    if let Some(prev) = last_pts_100ns
                        && pts <= prev
                    {
                        pts = prev + last_dur_100ns.max(1);
                    }
                    let dur = if raw_dur > 0 {
                        raw_dur
                    } else {
                        default_dur_100ns
                    };
                    sample.SetSampleTime(pts).map_err(err("SetSampleTime"))?;
                    sample
                        .SetSampleDuration(dur)
                        .map_err(err("SetSampleDuration"))?;
                    writer
                        .WriteSample(stream, &sample)
                        .map_err(err("WriteSample"))?;
                    last_pts_100ns = Some(pts);
                    last_dur_100ns = dur;
                    samples_copied += 1;
                }
            }
            if let Some(prev) = last_pts_100ns {
                offset_100ns = prev + last_dur_100ns.max(default_dur_100ns);
            }
        }
        if samples_copied == 0 {
            return Err(RemuxError::MediaFoundation(
                "no video samples copied".into(),
            ));
        }
        unsafe { writer.Finalize().map_err(err("Finalize"))? };
        Ok((samples_copied, offset_100ns / 10))
    })();
    drop(mf_session);
    outcome
}

/// Opens the platform's default lossless passthrough MP4 remuxer.
pub fn open_default_remuxer() -> Result<Box<dyn Mp4Remuxer>, RemuxError> {
    #[cfg(windows)]
    {
        Ok(Box::new(MfStreamCopyRemuxer))
    }
    #[cfg(target_os = "macos")]
    {
        Ok(Box::new(crate::MacAvfRemuxer))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Err(RemuxError::MediaFoundation(
            "no native MP4 remuxer on this platform".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lgpl_gate_rejects_every_banned_token() {
        for token in BANNED_FFMPEG_TOKENS {
            let err = verify_lgpl_buildconf(&format!("--prefix=/opt/ffmpeg\n{token}\n"))
                .expect_err("banned token must fail");
            assert!(matches!(err, RemuxError::NonLgplFfmpeg { token: t } if t == token));
        }
    }

    #[test]
    fn lgpl_gate_accepts_disabled_flags() {
        let conf = "--enable-shared\n--disable-gpl --disable-nonfree --disable-libx264 --disable-libx265\n";
        verify_lgpl_buildconf(conf).expect("disabled flags are LGPL-clean");
    }
}
