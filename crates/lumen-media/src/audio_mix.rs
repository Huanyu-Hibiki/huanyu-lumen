//! Pure IR-agnostic dual-track variable-speed PCM mixer shared by preview
//! (`AudioClock`) and export (`lumen-export`) so preview ≡ export sample-for-sample.

use crate::wav::PcmMono;

/// Hard upper bound on a single mixed buffer (4 hours) to guard against
/// corrupted durations or metadata triggering unbounded allocations.
pub const MAX_MIX_DURATION_US: i64 = 4 * 3600 * 1_000_000;

/// One mono PCM clip positioned on the output timeline.
#[derive(Debug, Clone, Copy)]
pub struct AudioMixClip<'a> {
    pub timeline_start_us: i64,
    pub timeline_end_us: i64,
    pub source_start_us: i64,
    pub speed: f64,
    pub gain_db: f32,
    pub pcm: &'a PcmMono,
}

/// Mixes `clips` into a clamped mono `f32` buffer over `[0, total_duration_us)`
/// at `sample_rate` Hz using linear-interpolation resampling and `10^(gain_db/20)`.
/// Invalid or zero-length inputs are skipped safely without panicking or producing NaN.
pub fn mix_clips_mono(
    clips: &[AudioMixClip<'_>],
    total_duration_us: i64,
    sample_rate: u32,
) -> Vec<f32> {
    if total_duration_us <= 0 || total_duration_us > MAX_MIX_DURATION_US || sample_rate == 0 {
        return Vec::new();
    }
    let total_frames_u128 = (total_duration_us as u128 * u128::from(sample_rate)) / 1_000_000;
    let Ok(total_frames) = usize::try_from(total_frames_u128) else {
        return Vec::new();
    };
    if total_frames == 0 {
        return Vec::new();
    }

    let mut mix_mono = Vec::new();
    if mix_mono.try_reserve_exact(total_frames).is_err() {
        return Vec::new();
    }
    mix_mono.resize(total_frames, 0.0_f32);
    let inv_out_rate = 1.0 / f64::from(sample_rate);

    for clip in clips {
        if clip.timeline_end_us <= clip.timeline_start_us
            || clip.pcm.sample_rate == 0
            || clip.pcm.samples.is_empty()
            || !clip.speed.is_finite()
            || clip.speed <= 0.0
            || !clip.gain_db.is_finite()
        {
            continue;
        }
        let start_idx = ((clip.timeline_start_us.max(0) as u128 * u128::from(sample_rate))
            / 1_000_000) as usize;
        let end_idx =
            ((clip.timeline_end_us.max(0) as u128 * u128::from(sample_rate)) / 1_000_000) as usize;
        let start_idx = start_idx.min(total_frames);
        let end_idx = end_idx.min(total_frames);
        if start_idx >= end_idx {
            continue;
        }

        let gain = 10.0_f32.powf(clip.gain_db / 20.0);
        let src_start_sec = clip.source_start_us as f64 / 1_000_000.0;
        let src_rate = clip.pcm.sample_rate as f64;
        let max_idx = (clip.pcm.samples.len() - 1) as f64;

        for (offset, dst) in mix_mono[start_idx..end_idx].iter_mut().enumerate() {
            let src_pos = (src_start_sec + offset as f64 * inv_out_rate * clip.speed) * src_rate;
            if !src_pos.is_finite() || src_pos < 0.0 || src_pos > max_idx {
                continue;
            }
            let idx0 = src_pos.floor() as usize;
            let frac = (src_pos - idx0 as f64) as f32;
            let s0 = clip.pcm.samples[idx0];
            let s1 = if idx0 + 1 < clip.pcm.samples.len() {
                clip.pcm.samples[idx0 + 1]
            } else {
                s0
            };
            *dst += (s0 + (s1 - s0) * frac) * gain;
        }
    }

    for sample in &mut mix_mono {
        *sample = if sample.is_finite() {
            sample.clamp(-1.0, 1.0)
        } else {
            0.0
        };
    }
    mix_mono
}

/// Converts mono `f32` samples into interleaved stereo `i16` PCM (L = R).
pub fn mono_f32_to_stereo_s16(mono: &[f32]) -> Vec<i16> {
    let mut pcm_s16 = Vec::with_capacity(mono.len() * 2);
    for &sample in mono {
        let clamped = if sample.is_finite() {
            sample.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let q = (clamped * 32_767.0).round() as i16;
        pcm_s16.push(q);
        pcm_s16.push(q);
    }
    pcm_s16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_excessive_duration_without_allocating() {
        assert!(mix_clips_mono(&[], MAX_MIX_DURATION_US + 1, 48_000).is_empty());
        assert!(mix_clips_mono(&[], i64::MAX, 48_000).is_empty());
        assert!(mix_clips_mono(&[], 1_000_000, 0).is_empty());
    }
}
