//! The `VideoEncoder` seam (architecture §3 `HardwareCodec`): encoders consume NV12
//! frames with a microsecond presentation timestamp and write a container file.

use std::path::Path;

const ALLOWED_AUDIO_SAMPLE_RATES: [u32; 2] = [44_100, 48_000];
const ALLOWED_AUDIO_CHANNELS: [u16; 2] = [1, 2];
const ALLOWED_AUDIO_BITRATES_BPS: [u32; 4] = [96_000, 128_000, 160_000, 192_000];

/// Encoder settings. `gop_frames` is kept at or below `fps` so a recording is seekable
/// to within one second (decision T11: low GOP).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EncoderConfig {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_bps: u32,
}

impl EncoderConfig {
    pub fn gop_frames(&self) -> u32 {
        self.fps
    }

    /// Validates video geometry and cadence invariants shared across OS encoders
    /// (`fps > 0`, even dimensions `>= 2`, non-overflowing NV12 byte count).
    pub fn validate_video(&self) -> Result<(), EncoderError> {
        if self.fps == 0 {
            return Err(EncoderError::MediaFoundation("fps must be positive".into()));
        }
        if self.width < 2 || self.height < 2 || self.width % 2 != 0 || self.height % 2 != 0 {
            return Err(EncoderError::MediaFoundation(format!(
                "NV12 requires even dimensions >= 2x2, got {}x{}",
                self.width, self.height
            )));
        }
        let w = usize::try_from(self.width)
            .map_err(|_| EncoderError::MediaFoundation("width overflow".into()))?;
        let h = usize::try_from(self.height)
            .map_err(|_| EncoderError::MediaFoundation("height overflow".into()))?;
        w.checked_mul(h)
            .and_then(|px| px.checked_mul(3))
            .ok_or_else(|| EncoderError::MediaFoundation("NV12 frame byte size overflow".into()))?;
        Ok(())
    }

    /// The NV12 frame size this configuration expects. Errors (never panics:
    /// release builds abort on panic) when the geometry overflows `usize`.
    pub fn nv12_frame_bytes(&self) -> Result<usize, EncoderError> {
        (self.width as usize)
            .checked_mul(self.height as usize)
            .and_then(|px| px.checked_mul(3))
            .map(|b| b / 2)
            .ok_or_else(|| EncoderError::MediaFoundation("NV12 frame byte size overflow".into()))
    }
}

/// Output AAC-LC audio stream configuration for hardware MP4 muxing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioEncoderConfig {
    pub sample_rate: u32,
    pub channels: u16,
    pub bitrate_bps: u32,
}

impl AudioEncoderConfig {
    /// Standard 48 kHz stereo 192 kbps AAC-LC output configuration.
    pub const fn stereo_48k() -> Self {
        Self {
            sample_rate: 48_000,
            channels: 2,
            bitrate_bps: 192_000,
        }
    }

    pub fn validate(&self) -> Result<(), EncoderError> {
        if !ALLOWED_AUDIO_SAMPLE_RATES.contains(&self.sample_rate) {
            return Err(EncoderError::MediaFoundation(format!(
                "unsupported AAC sample rate {} (expected 44100 or 48000)",
                self.sample_rate
            )));
        }
        if !ALLOWED_AUDIO_CHANNELS.contains(&self.channels) {
            return Err(EncoderError::MediaFoundation(format!(
                "unsupported AAC channel count {} (expected 1 or 2)",
                self.channels
            )));
        }
        if !ALLOWED_AUDIO_BITRATES_BPS.contains(&self.bitrate_bps) {
            return Err(EncoderError::MediaFoundation(format!(
                "unsupported AAC bitrate {} bps (expected 96/128/160/192 kbps)",
                self.bitrate_bps
            )));
        }
        Ok(())
    }
}

#[derive(Debug, thiserror::Error)]
pub enum EncoderError {
    #[error("frame {index}: expected {expected} NV12 bytes, got {actual}")]
    BadFrameSize {
        index: u64,
        expected: usize,
        actual: usize,
    },
    #[error("frame {index}: timestamps must increase (got {pts_us}us after {last_us}us)")]
    NonMonotonicPts {
        index: u64,
        pts_us: i64,
        last_us: i64,
    },
    #[error("media foundation: {0}")]
    MediaFoundation(String),
    #[error("unsupported: {0}")]
    Unsupported(String),
    #[error("io: {0}")]
    Io(String),
}

/// Consumes NV12 frames (and optionally interleaved 16-bit PCM audio) in presentation
/// order and finalizes into a container.
pub trait VideoEncoder {
    fn write_frame(&mut self, pts_us: i64, nv12: &[u8]) -> Result<(), EncoderError>;
    /// Optional interleaved signed 16-bit PCM audio stream muxing.
    fn write_audio_pcm_s16(&mut self, _pts_us: i64, _pcm_s16: &[i16]) -> Result<(), EncoderError> {
        Err(EncoderError::Unsupported(
            "encoder does not support audio muxing".into(),
        ))
    }
    /// Non-blocking readiness hint for cooperative video/audio interleaving.
    fn video_ready(&self) -> bool {
        true
    }
    /// Non-blocking readiness hint for cooperative audio pumping.
    fn audio_ready(&self) -> bool {
        false
    }
    /// Idempotently marks the audio stream complete before container finalize.
    fn finish_audio(&mut self) -> Result<(), EncoderError> {
        Ok(())
    }
    /// Diagnostic backend label recorded in export reports and manifests.
    fn backend_label(&self) -> &str {
        "unknown"
    }
    /// Flushes and closes the container. Consumes the encoder: it cannot be reused.
    fn finalize(self: Box<Self>) -> Result<(), EncoderError>;
}

/// Opens the platform's native hardware MP4 encoder (Windows Media Foundation on
/// Windows; macOS VideoToolbox on macOS).
pub fn open_video_encoder(
    path: &Path,
    video: EncoderConfig,
    audio: Option<AudioEncoderConfig>,
) -> Result<Box<dyn VideoEncoder>, EncoderError> {
    open_video_encoder_for(path, video, audio, true)
}

/// `realtime = false` selects an encoder that never drops samples (offline export);
/// live capture passes `true` so a slow encoder cannot stall the recorder.
pub fn open_video_encoder_for(
    path: &Path,
    video: EncoderConfig,
    audio: Option<AudioEncoderConfig>,
    realtime: bool,
) -> Result<Box<dyn VideoEncoder>, EncoderError> {
    #[cfg(windows)]
    {
        let _ = realtime;
        let enc = crate::mf::WinMfEncoder::create_with_audio(path, video, audio)?;
        Ok(Box::new(enc))
    }
    #[cfg(target_os = "macos")]
    {
        let enc = crate::mac_vt::MacVtEncoder::create_with_usage(path, video, audio, realtime)?;
        Ok(Box::new(enc))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (path, video, audio);
        Err(EncoderError::Unsupported(
            "no native hardware video encoder on this platform".into(),
        ))
    }
}

/// A test double: validates frame sizes and timestamps exactly like a real encoder, but
/// only counts frames. Its "file" is the summary returned by [`NullEncoder::output`].
#[derive(Debug)]
pub struct NullEncoder {
    config: EncoderConfig,
    frames: u64,
    last_pts_us: Option<i64>,
}

impl NullEncoder {
    pub fn new(config: EncoderConfig) -> Self {
        NullEncoder {
            config,
            frames: 0,
            last_pts_us: None,
        }
    }

    /// A deterministic stand-in for an encoded file (one line per frame).
    pub fn output(&self) -> Vec<u8> {
        format!(
            "null-encoder:{}x{}@{}fps:{}frames\n",
            self.config.width, self.config.height, self.config.fps, self.frames
        )
        .into_bytes()
    }
}

impl VideoEncoder for NullEncoder {
    fn write_frame(&mut self, pts_us: i64, nv12: &[u8]) -> Result<(), EncoderError> {
        check_frame(&self.config, self.frames, self.last_pts_us, pts_us, nv12)?;
        self.last_pts_us = Some(pts_us);
        self.frames += 1;
        Ok(())
    }

    fn backend_label(&self) -> &str {
        "null-encoder"
    }

    fn finalize(self: Box<Self>) -> Result<(), EncoderError> {
        Ok(())
    }
}

/// Validates a frame against `config` exactly the way every encoder must.
pub(crate) fn check_frame(
    config: &EncoderConfig,
    index: u64,
    last_pts_us: Option<i64>,
    pts_us: i64,
    nv12: &[u8],
) -> Result<(), EncoderError> {
    config.validate_video()?;
    let expected = config.nv12_frame_bytes()?;
    if nv12.len() != expected {
        return Err(EncoderError::BadFrameSize {
            index,
            expected,
            actual: nv12.len(),
        });
    }
    if let Some(last) = last_pts_us {
        if pts_us <= last {
            return Err(EncoderError::NonMonotonicPts {
                index,
                pts_us,
                last_us: last,
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `panic = "abort"` in release: an encoder fed absurd geometry must fail
    /// with an error, never take the process down.
    #[test]
    fn null_encoder_rejects_overflowing_geometry_without_panicking() {
        let mut enc = NullEncoder::new(EncoderConfig {
            width: u32::MAX - 1,
            height: u32::MAX - 1,
            fps: 30,
            bitrate_bps: 1_000_000,
        });
        assert!(enc.write_frame(0, &[]).is_err());
        let mut odd = NullEncoder::new(EncoderConfig {
            width: 321,
            height: 240,
            fps: 30,
            bitrate_bps: 1_000_000,
        });
        assert!(odd.write_frame(0, &vec![0; 321 * 240 * 3 / 2]).is_err());
        let mut zero_fps = NullEncoder::new(EncoderConfig {
            width: 320,
            height: 240,
            fps: 0,
            bitrate_bps: 1_000_000,
        });
        assert!(
            zero_fps
                .write_frame(0, &vec![0; 320 * 240 * 3 / 2])
                .is_err()
        );
    }
}
