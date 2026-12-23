//! Windows Media Foundation AAC audio stream helper (`IMFSinkWriter`) and MP4
//! audio-track inspection (M4 slice ④).
//!
//! Separated from [`crate::mf`] so each source file stays well below the
//! 400-line guardrail. Uses the OS built-in AAC encoder MFT (zero GPL/external
//! codec crates).

use windows::Win32::Media::MediaFoundation::*;

use crate::encoder::EncoderError;

const ALLOWED_SAMPLE_RATES: [u32; 2] = [44_100, 48_000];
const ALLOWED_CHANNELS: [u16; 2] = [1, 2];
const ALLOWED_BITRATES_BPS: [u32; 4] = [96_000, 128_000, 160_000, 192_000];
const AAC_LC_PROFILE_LEVEL: u32 = 0x29;

/// Output AAC stream configuration for [`crate::mf::WinMfEncoder::create_with_audio`].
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
        if !ALLOWED_SAMPLE_RATES.contains(&self.sample_rate) {
            return Err(EncoderError::MediaFoundation(format!(
                "unsupported AAC sample rate {} (expected 44100 or 48000)",
                self.sample_rate
            )));
        }
        if !ALLOWED_CHANNELS.contains(&self.channels) {
            return Err(EncoderError::MediaFoundation(format!(
                "unsupported AAC channel count {} (expected 1 or 2)",
                self.channels
            )));
        }
        if !ALLOWED_BITRATES_BPS.contains(&self.bitrate_bps) {
            return Err(EncoderError::MediaFoundation(format!(
                "unsupported AAC bitrate {} bps (expected 96/128/160/192 kbps)",
                self.bitrate_bps
            )));
        }
        Ok(())
    }
}

fn mf_err(context: &'static str) -> impl Fn(windows::core::Error) -> EncoderError {
    move |e| EncoderError::MediaFoundation(format!("{context}: {e}"))
}

/// Registers an AAC output stream with 16-bit PCM input on `writer`.
/// Must be called BEFORE `writer.BeginWriting()`.
pub(crate) fn configure_mf_aac_stream(
    writer: &IMFSinkWriter,
    cfg: AudioEncoderConfig,
) -> Result<u32, EncoderError> {
    cfg.validate()?;
    let channels = u32::from(cfg.channels);
    let block_align = channels * 2;
    let pcm_bytes_per_sec = cfg.sample_rate * block_align;
    unsafe {
        let output = MFCreateMediaType().map_err(mf_err("MFCreateMediaType(audio out)"))?;
        output
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)
            .map_err(mf_err("audio out major type"))?;
        output
            .SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)
            .map_err(mf_err("audio out AAC subtype"))?;
        output
            .SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)
            .map_err(mf_err("audio out bits per sample"))?;
        output
            .SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, cfg.sample_rate)
            .map_err(mf_err("audio out sample rate"))?;
        output
            .SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, channels)
            .map_err(mf_err("audio out channels"))?;
        output
            .SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, cfg.bitrate_bps / 8)
            .map_err(mf_err("audio out avg bytes/sec"))?;
        output
            .SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0)
            .map_err(mf_err("audio out AAC payload type"))?;
        output
            .SetUINT32(
                &MF_MT_AAC_AUDIO_PROFILE_LEVEL_INDICATION,
                AAC_LC_PROFILE_LEVEL,
            )
            .map_err(mf_err("audio out AAC profile level"))?;
        let stream = writer
            .AddStream(&output)
            .map_err(mf_err("AddStream(audio)"))?;

        let input = MFCreateMediaType().map_err(mf_err("MFCreateMediaType(audio in)"))?;
        input
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)
            .map_err(mf_err("audio in major type"))?;
        input
            .SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)
            .map_err(mf_err("audio in PCM subtype"))?;
        input
            .SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)
            .map_err(mf_err("audio in bits per sample"))?;
        input
            .SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, cfg.sample_rate)
            .map_err(mf_err("audio in sample rate"))?;
        input
            .SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, channels)
            .map_err(mf_err("audio in channels"))?;
        input
            .SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, block_align)
            .map_err(mf_err("audio in block alignment"))?;
        input
            .SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, pcm_bytes_per_sec)
            .map_err(mf_err("audio in avg bytes/sec"))?;
        input
            .SetUINT32(&MF_MT_ALL_SAMPLES_INDEPENDENT, 1)
            .map_err(mf_err("audio in independent samples"))?;
        writer
            .SetInputMediaType(stream, &input, None)
            .map_err(mf_err("SetInputMediaType(audio)"))?;
        Ok(stream)
    }
}

/// Writes an interleaved 16-bit signed PCM sample buffer into `stream`.
pub(crate) fn write_mf_pcm_sample(
    writer: &IMFSinkWriter,
    stream: u32,
    pts_us: i64,
    cfg: AudioEncoderConfig,
    pcm_s16: &[i16],
) -> Result<(), EncoderError> {
    if pcm_s16.is_empty() {
        return Ok(());
    }
    let channels = usize::from(cfg.channels);
    if channels == 0 || pcm_s16.len() % channels != 0 {
        return Err(EncoderError::MediaFoundation(format!(
            "PCM sample length {} is not divisible by channel count {}",
            pcm_s16.len(),
            cfg.channels
        )));
    }
    let frames = pcm_s16.len() / channels;
    let byte_len = std::mem::size_of_val(pcm_s16);
    if byte_len > u32::MAX as usize {
        return Err(EncoderError::MediaFoundation(
            "PCM audio chunk exceeds 4 GiB".into(),
        ));
    }
    let duration_100ns = (frames as i64 * 10_000_000) / i64::from(cfg.sample_rate);
    unsafe {
        let buffer =
            MFCreateMemoryBuffer(byte_len as u32).map_err(mf_err("MFCreateMemoryBuffer(audio)"))?;
        let mut data: *mut u8 = std::ptr::null_mut();
        buffer
            .Lock(&mut data, None, None)
            .map_err(mf_err("audio buffer lock"))?;
        #[cfg(target_endian = "little")]
        {
            std::ptr::copy_nonoverlapping(pcm_s16.as_ptr() as *const u8, data, byte_len);
        }
        #[cfg(not(target_endian = "little"))]
        for (idx, sample) in pcm_s16.iter().enumerate() {
            let le = sample.to_le_bytes();
            std::ptr::copy_nonoverlapping(le.as_ptr(), data.add(idx * 2), 2);
        }
        buffer.Unlock().map_err(mf_err("audio buffer unlock"))?;
        buffer
            .SetCurrentLength(byte_len as u32)
            .map_err(mf_err("audio SetCurrentLength"))?;

        let sample = MFCreateSample().map_err(mf_err("MFCreateSample(audio)"))?;
        sample
            .AddBuffer(&buffer)
            .map_err(mf_err("audio AddBuffer"))?;
        sample
            .SetSampleTime(pts_us * 10)
            .map_err(mf_err("audio SetSampleTime"))?;
        sample
            .SetSampleDuration(duration_100ns.max(1))
            .map_err(mf_err("audio SetSampleDuration"))?;
        writer
            .WriteSample(stream, &sample)
            .map_err(mf_err("WriteSample(audio)"))?;
    }
    Ok(())
}

/// Returns `true` if the MP4 container declares at least one `soun` track
/// under `moov/trak/mdia/hdlr`.
pub(crate) fn parse_boxes(bytes: &[u8], start: usize, end: usize) -> Vec<([u8; 4], usize, u32)> {
    let mut out = Vec::new();
    let mut offset = start;
    while offset + 8 <= end {
        let raw = u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap_or([0; 4]));
        let kind: [u8; 4] = bytes[offset + 4..offset + 8].try_into().unwrap_or([0; 4]);
        let size = match raw {
            0 => end - offset,
            1 if offset + 16 <= end => {
                let ext =
                    u64::from_be_bytes(bytes[offset + 8..offset + 16].try_into().unwrap_or([0; 8]));
                match usize::try_from(ext) {
                    Ok(n) if n >= 16 => n,
                    _ => break,
                }
            }
            s if s >= 8 => s as usize,
            _ => break,
        };
        if offset.saturating_add(size) > end {
            break;
        }
        out.push((kind, offset, u32::try_from(size).unwrap_or(u32::MAX)));
        offset += size;
    }
    out
}

/// Parses the top-level ISO BMFF boxes of an MP4 file: `(type, offset, size)` in order.
pub fn mp4_top_level_boxes(bytes: &[u8]) -> Vec<([u8; 4], usize, u32)> {
    parse_boxes(bytes, 0, bytes.len())
}

/// Presentation duration declared by the `mvhd` box, in seconds (v0 and v1 boxes).
pub fn mp4_duration_seconds(bytes: &[u8]) -> Option<f64> {
    let (_, moov, size) = mp4_top_level_boxes(bytes)
        .into_iter()
        .find(|(k, _, _)| k == b"moov")?;
    let (_, mvhd, _) = parse_boxes(bytes, moov + 8, moov + size as usize)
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

/// Returns `true` if the MP4 container declares at least one `soun` track
/// under `moov/trak/mdia/hdlr`.
pub fn mp4_has_audio_track(bytes: &[u8]) -> bool {
    let Some((_, moov, moov_size)) = parse_boxes(bytes, 0, bytes.len())
        .into_iter()
        .find(|(k, _, _)| k == b"moov")
    else {
        return false;
    };
    let moov_end = moov.saturating_add(moov_size as usize).min(bytes.len());
    for (kind, trak, trak_size) in parse_boxes(bytes, moov + 8, moov_end) {
        if &kind != b"trak" {
            continue;
        }
        let trak_end = trak.saturating_add(trak_size as usize).min(moov_end);
        let Some((_, mdia, mdia_size)) = parse_boxes(bytes, trak + 8, trak_end)
            .into_iter()
            .find(|(k, _, _)| k == b"mdia")
        else {
            continue;
        };
        let mdia_end = mdia.saturating_add(mdia_size as usize).min(trak_end);
        for (m_kind, hdlr, hdlr_size) in parse_boxes(bytes, mdia + 8, mdia_end) {
            if &m_kind != b"hdlr" {
                continue;
            }
            let hdlr_end = hdlr.saturating_add(hdlr_size as usize).min(mdia_end);
            if hdlr + 20 <= hdlr_end && &bytes[hdlr + 16..hdlr + 20] == b"soun" {
                return true;
            }
        }
    }
    false
}
