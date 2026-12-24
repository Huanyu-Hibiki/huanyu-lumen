//! Windows Media Foundation AAC audio stream helper (`IMFSinkWriter`, M4 slice ④).
//!
//! Separated from [`crate::mf`] so each source file stays well below the
//! 400-line guardrail. Uses the OS built-in AAC encoder MFT (zero GPL/external
//! codec crates).

use windows::Win32::Media::MediaFoundation::*;

pub use crate::encoder::AudioEncoderConfig;
use crate::encoder::EncoderError;
pub use crate::mp4_inspect::{mp4_duration_seconds, mp4_has_audio_track, mp4_top_level_boxes};

const AAC_LC_PROFILE_LEVEL: u32 = 0x29;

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
