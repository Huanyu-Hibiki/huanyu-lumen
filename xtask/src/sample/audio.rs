//! Deterministic 48kHz speech-like signal for the sample's mic track.
//!
//! Each word of the screenplay becomes a harmonic tone whose pitch depends on the word
//! (so the waveform visibly follows the transcript); everything between words is silence.

use crate::sample::script::{DURATION_US, MIC_SAMPLE_RATE, lines};

const ATTACK_US: i64 = 50_000;
const RELEASE_US: i64 = 50_000;
const AMPLITUDE: f32 = 0.7;

fn sample_index(us: i64) -> usize {
    us as usize * MIC_SAMPLE_RATE as usize / 1_000_000
}

/// FNV-1a over the word, so the same word always gets the same pitch.
fn pitch_of(word: &str) -> f32 {
    let mut hash: u32 = 0x811C_9DC5;
    for b in word.bytes() {
        hash ^= u32::from(b);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    110.0 + (hash % 110) as f32
}

/// Every sample of the 30s mono track, in order.
pub fn synthesize_mic() -> Vec<i16> {
    let mut out = vec![0_i16; sample_index(DURATION_US)];
    for line in lines() {
        for (word, start_us, end_us) in line.words {
            let f0 = pitch_of(word);
            let (s, e) = (sample_index(start_us), sample_index(end_us));
            let len_us = end_us - start_us;
            for i in s..e.min(out.len()) {
                let dt_us = start_us + ((i - s) as i64 * 1_000_000 / MIC_SAMPLE_RATE as i64);
                let into = dt_us - start_us;
                let env = if into < ATTACK_US {
                    into as f32 / ATTACK_US as f32
                } else if len_us - into < RELEASE_US {
                    (len_us - into).max(0) as f32 / RELEASE_US as f32
                } else {
                    1.0
                };
                let phase = std::f32::consts::TAU * f0 * (into as f32 / 1_000_000.0);
                let voice =
                    0.5 * phase.sin() + 0.3 * (2.0 * phase).sin() + 0.2 * (3.0 * phase).sin();
                out[i] = (AMPLITUDE * env * voice * 32_767.0 * 0.6) as i16;
            }
        }
    }
    out
}

/// A standard 44-byte-header PCM16 mono WAV file.
pub fn wav_bytes(samples: &[i16], sample_rate: u32) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}
