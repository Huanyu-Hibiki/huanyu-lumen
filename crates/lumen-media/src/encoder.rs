//! The `VideoEncoder` seam (architecture §3 `HardwareCodec`): encoders consume NV12
//! frames with a microsecond presentation timestamp and write a container file.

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

    /// The NV12 frame size this configuration expects.
    pub fn nv12_frame_bytes(&self) -> usize {
        (self.width as usize * self.height as usize * 3) / 2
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
    #[error("io: {0}")]
    Io(String),
}

/// Consumes NV12 frames in presentation order and finalizes into a container.
pub trait VideoEncoder {
    fn write_frame(&mut self, pts_us: i64, nv12: &[u8]) -> Result<(), EncoderError>;
    /// Flushes and closes the container. Consumes the encoder: it cannot be reused.
    fn finalize(self: Box<Self>) -> Result<(), EncoderError>;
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
    let expected = config.nv12_frame_bytes();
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
