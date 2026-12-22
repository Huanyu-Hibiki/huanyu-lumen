use std::f64::consts::PI;

use lumen_ir::TimeUs;

use crate::error::AsrError;

pub const WHISPER_SAMPLE_RATE: u32 = 16_000;
const RESAMPLE_HALF_TAPS: isize = 16;

/// Mono `f32` PCM sampled at [`WHISPER_SAMPLE_RATE`] (16 kHz).
#[derive(Debug, Clone, PartialEq)]
pub struct Pcm16k {
    pub samples: Vec<f32>,
}

impl Pcm16k {
    pub fn duration_us(&self) -> TimeUs {
        let us = (self.samples.len() as i128 * 1_000_000) / i128::from(WHISPER_SAMPLE_RATE);
        TimeUs(us as i64)
    }
}

/// Energy/silence VAD tuning parameters (all durations in microseconds).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VadConfig {
    pub frame_us: i64,
    pub hop_us: i64,
    pub rms_threshold: f32,
    pub min_speech_us: i64,
    pub min_silence_us: i64,
    pub pad_us: i64,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            frame_us: 30_000,
            hop_us: 10_000,
            rms_threshold: 0.015,
            min_speech_us: 150_000,
            min_silence_us: 400_000,
            pad_us: 200_000,
        }
    }
}

/// Detected speech interval in Source Time microseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpeechSpan {
    pub start_us: TimeUs,
    pub end_us: TimeUs,
}

/// Parses a RIFF/WAVE PCM16 file into mono `f32` samples and its sample rate.
pub fn parse_wav_mono(bytes: &[u8]) -> Result<(Vec<f32>, u32), AsrError> {
    if bytes.len() < 36 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(AsrError::Wav("not a RIFF/WAVE header".into()));
    }
    let mut offset = 12_usize;
    let mut format = 0_u16;
    let mut channels = 0_u16;
    let mut sample_rate = 0_u32;
    let mut bits = 0_u16;
    let mut data: Option<&[u8]> = None;

    while offset + 8 <= bytes.len() {
        let id = &bytes[offset..offset + 4];
        let size =
            u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap_or([0; 4])) as usize;
        let body = offset + 8;
        let end = body.saturating_add(size).min(bytes.len());
        match id {
            b"fmt " => {
                let chunk = &bytes[body..end];
                if chunk.len() < 16 {
                    return Err(AsrError::Wav("fmt chunk smaller than 16 bytes".into()));
                }
                format = u16::from_le_bytes(chunk[0..2].try_into().unwrap_or([0; 2]));
                channels = u16::from_le_bytes(chunk[2..4].try_into().unwrap_or([0; 2]));
                sample_rate = u32::from_le_bytes(chunk[4..8].try_into().unwrap_or([0; 4]));
                bits = u16::from_le_bytes(chunk[14..16].try_into().unwrap_or([0; 2]));
            }
            b"data" => data = Some(&bytes[body..end]),
            _ => {}
        }
        let step = 8_usize.saturating_add(size).saturating_add(size & 1);
        offset = match offset.checked_add(step) {
            Some(next) if next > offset => next,
            _ => break,
        };
    }

    if format != 1 {
        return Err(AsrError::Wav(format!(
            "unsupported WAV format tag {format}"
        )));
    }
    if bits != 16 {
        return Err(AsrError::Wav(format!("unsupported bit depth {bits}")));
    }
    if channels == 0 || sample_rate == 0 {
        return Err(AsrError::Wav(
            "channels and sample rate must be non-zero".into(),
        ));
    }
    let pcm_bytes = data.ok_or_else(|| AsrError::Wav("missing data chunk".into()))?;
    let ch_count = usize::from(channels);
    let frame_bytes = ch_count * 2;
    let frames = pcm_bytes.len() / frame_bytes;
    let mut mono = Vec::with_capacity(frames);
    let inv_scale = 1.0 / (i16::MAX as f32 * ch_count as f32);
    for frame in 0..frames {
        let base = frame * frame_bytes;
        let mut acc = 0.0_f32;
        for ch in 0..ch_count {
            let i = base + ch * 2;
            let sample = i16::from_le_bytes([pcm_bytes[i], pcm_bytes[i + 1]]);
            acc += sample as f32;
        }
        mono.push(acc * inv_scale);
    }
    Ok((mono, sample_rate))
}

/// Resamples mono `f32` PCM to 16 kHz via a normalized Hann-windowed sinc kernel.
pub fn resample_to_16k(samples: &[f32], src_rate: u32) -> Result<Pcm16k, AsrError> {
    if src_rate == 0 {
        return Err(AsrError::InvalidAudio("source sample rate is 0".into()));
    }
    if samples.is_empty() || src_rate == WHISPER_SAMPLE_RATE {
        return Ok(Pcm16k {
            samples: samples.to_vec(),
        });
    }
    let ratio = f64::from(src_rate) / f64::from(WHISPER_SAMPLE_RATE);
    let cutoff = (f64::from(WHISPER_SAMPLE_RATE) / f64::from(src_rate)).min(1.0) * 0.9;
    let out_len =
        ((samples.len() as u128 * u128::from(WHISPER_SAMPLE_RATE)) / u128::from(src_rate)) as usize;
    let src_len = samples.len() as isize;
    let mut out = Vec::with_capacity(out_len);

    for i in 0..out_len {
        let center = i as f64 * ratio;
        let base = center.floor() as isize;
        let mut acc = 0.0_f64;
        let mut weight_sum = 0.0_f64;
        for k in -RESAMPLE_HALF_TAPS..=RESAMPLE_HALF_TAPS {
            let idx = base + k;
            let clamped = idx.clamp(0, src_len - 1) as usize;
            let x = idx as f64 - center;
            let sinc = if x.abs() < 1e-9 {
                1.0
            } else {
                let px = PI * x * cutoff;
                px.sin() / px
            };
            let w_pos = (x / (RESAMPLE_HALF_TAPS as f64 + 1.0)).clamp(-1.0, 1.0);
            let hann = 0.5 * (1.0 + (PI * w_pos).cos());
            let weight = sinc * hann;
            acc += f64::from(samples[clamped]) * weight;
            weight_sum += weight;
        }
        let val = if weight_sum.abs() > 1e-12 {
            (acc / weight_sum) as f32
        } else {
            0.0
        };
        out.push(val.clamp(-1.0, 1.0));
    }
    Ok(Pcm16k { samples: out })
}

/// Encodes 16 kHz mono PCM into a canonical 44-byte-header PCM16 RIFF/WAVE buffer.
pub fn write_wav_16k_pcm16(pcm: &Pcm16k) -> Vec<u8> {
    let data_len = (pcm.samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&WHISPER_SAMPLE_RATE.to_le_bytes());
    out.extend_from_slice(&(WHISPER_SAMPLE_RATE * 2).to_le_bytes());
    out.extend_from_slice(&2_u16.to_le_bytes());
    out.extend_from_slice(&16_u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for &sample in &pcm.samples {
        let q = (sample.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16;
        out.extend_from_slice(&q.to_le_bytes());
    }
    out
}

/// Detects non-overlapping speech intervals using RMS frame energy + hangover padding.
pub fn detect_speech_spans(pcm: &Pcm16k, config: VadConfig) -> Vec<SpeechSpan> {
    if pcm.samples.is_empty() || config.frame_us <= 0 || config.hop_us <= 0 {
        return Vec::new();
    }
    let frame_len =
        ((config.frame_us * i64::from(WHISPER_SAMPLE_RATE)) / 1_000_000).max(1) as usize;
    let hop_len = ((config.hop_us * i64::from(WHISPER_SAMPLE_RATE)) / 1_000_000).max(1) as usize;
    let duration_us = pcm.duration_us().0;

    let mut raw: Vec<(i64, i64)> = Vec::new();
    let mut active_start: Option<i64> = None;
    let mut pos = 0_usize;
    while pos < pcm.samples.len() {
        let end = (pos + frame_len).min(pcm.samples.len());
        let slice = &pcm.samples[pos..end];
        let sum_sq: f32 = slice.iter().map(|s| s * s).sum();
        let rms = (sum_sq / slice.len() as f32).sqrt();
        let t_start = ((pos as i128 * 1_000_000) / i128::from(WHISPER_SAMPLE_RATE)) as i64;
        let t_end = ((end as i128 * 1_000_000) / i128::from(WHISPER_SAMPLE_RATE)) as i64;
        if rms >= config.rms_threshold {
            if active_start.is_none() {
                active_start = Some(t_start);
            }
        } else if let Some(start) = active_start.take() {
            raw.push((start, t_end));
        }
        if end == pcm.samples.len() {
            break;
        }
        pos += hop_len;
    }
    if let Some(start) = active_start {
        raw.push((start, duration_us));
    }

    // Merge spans separated by short silences before filtering tiny blips.
    let mut merged: Vec<(i64, i64)> = Vec::new();
    for (s, e) in raw {
        if let Some(last) = merged.last_mut()
            && s - last.1 < config.min_silence_us
        {
            last.1 = last.1.max(e);
            continue;
        }
        merged.push((s, e));
    }

    let mut padded: Vec<SpeechSpan> = Vec::new();
    for (s, e) in merged {
        if e - s < config.min_speech_us {
            continue;
        }
        let ps = (s - config.pad_us).max(0);
        let pe = (e + config.pad_us).min(duration_us);
        if let Some(last) = padded.last_mut()
            && ps <= last.end_us.0
        {
            last.end_us = TimeUs(last.end_us.0.max(pe));
            continue;
        }
        if ps < pe {
            padded.push(SpeechSpan {
                start_us: TimeUs(ps),
                end_us: TimeUs(pe),
            });
        }
    }
    padded
}
