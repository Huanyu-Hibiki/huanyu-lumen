//! Minimal RIFF/WAVE reader for the sample-package audio track (decision:
//! the sample generator pins PCM s16le, so only that container is parsed —
//! no codec crate needed).

use thiserror::Error;

#[derive(Debug, Error)]
pub enum WavError {
    #[error("not a RIFF/WAVE file")]
    NotRiff,
    #[error("unsupported WAVE format: {0}")]
    Unsupported(&'static str),
    #[error("data chunk missing")]
    NoData,
}

/// Decoded PCM: one f32 sample per frame (mono), plus the sample rate.
#[derive(Debug, Clone, PartialEq)]
pub struct PcmMono {
    pub sample_rate: u32,
    pub samples: Vec<f32>,
}

/// Parses a PCM s16le/mono or s16le/stereo RIFF/WAVE file into mono f32.
/// Stereo is downmixed by averaging; anything but PCM (format tag 1) or
/// 16-bit is rejected.
pub fn parse_pcm_mono(bytes: &[u8]) -> Result<PcmMono, WavError> {
    const MIN: usize = 12 + 8 + 16;
    if bytes.len() < MIN || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(WavError::NotRiff);
    }
    let mut offset = 12usize;
    let mut sample_rate = 0u32;
    let mut channels = 0u16;
    let mut bits = 0u16;
    let mut format = 0u16;
    let mut data: Option<&[u8]> = None;
    while offset + 8 <= bytes.len() {
        let id = &bytes[offset..offset + 4];
        let size =
            u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap_or([0; 4])) as usize;
        let body = offset + 8;
        let end = (body + size).min(bytes.len());
        match id {
            b"fmt " => {
                let chunk = &bytes[body..end];
                if chunk.len() < 16 {
                    return Err(WavError::Unsupported("fmt chunk too small"));
                }
                format = u16::from_le_bytes(chunk[0..2].try_into().unwrap_or([0; 2]));
                channels = u16::from_le_bytes(chunk[2..4].try_into().unwrap_or([0; 2]));
                sample_rate = u32::from_le_bytes(chunk[4..8].try_into().unwrap_or([0; 4]));
                bits = u16::from_le_bytes(chunk[14..16].try_into().unwrap_or([0; 2]));
            }
            b"data" => data = Some(&bytes[body..end]),
            _ => {}
        }
        offset = body + size + (size & 1); // chunks are word-aligned
        if size == 0 && id == b"data" {
            break;
        }
    }
    if format != 1 {
        return Err(WavError::Unsupported("only PCM format tag 1"));
    }
    if bits != 16 {
        return Err(WavError::Unsupported("only 16-bit PCM"));
    }
    let bytes = data.ok_or(WavError::NoData)?;
    let frames = bytes.len() / 2 / channels.max(1) as usize;
    let mut samples = Vec::with_capacity(frames);
    for frame in 0..frames {
        let base = frame * 2 * channels.max(1) as usize;
        let mut acc = 0.0_f32;
        for ch in 0..channels.max(1) as usize {
            let i = base + ch * 2;
            if i + 2 > bytes.len() {
                break;
            }
            let s = i16::from_le_bytes(bytes[i..i + 2].try_into().unwrap_or([0; 2]));
            acc += s as f32 / i16::MAX as f32;
        }
        samples.push(acc / channels.max(1) as f32);
    }
    Ok(PcmMono {
        sample_rate,
        samples,
    })
}

#[cfg(test)]
mod golden {
    use super::*;

    /// Hand-built minimal WAV: RIFF header, 16-byte fmt (PCM, 2ch, 48000,
    /// 16-bit), 4 bytes of data (one stereo frame).
    #[test]
    fn parses_a_minimal_pcm_wave() {
        let mut wav = Vec::new();
        let data: [u8; 4] = [0x00, 0x00, 0xCD, 0xAB]; // L=0.0, R≈-0.6
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16_u32.to_le_bytes());
        wav.extend_from_slice(&1_u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&2_u16.to_le_bytes()); // stereo
        wav.extend_from_slice(&48_000_u32.to_le_bytes());
        wav.extend_from_slice(&(48_000 * 4_u32).to_le_bytes()); // byte rate
        wav.extend_from_slice(&4_u16.to_le_bytes()); // block align
        wav.extend_from_slice(&16_u16.to_le_bytes()); // bits
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
        wav.extend_from_slice(&data);

        let pcm = parse_pcm_mono(&wav).expect("parse");
        assert_eq!(pcm.sample_rate, 48_000);
        assert_eq!(pcm.samples.len(), 1);
        let expect_left = 0.0_f32;
        let expect_right = i16::from_le_bytes([0xCD, 0xAB]) as f32 / i16::MAX as f32;
        let want = (expect_left + expect_right) / 2.0;
        assert!((pcm.samples[0] - want).abs() < 1e-6);
    }
}
