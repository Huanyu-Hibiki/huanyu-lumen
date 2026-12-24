//! Public export types and dual-track PCM audio mixing + muxing cursor
//! (split from [`crate::export_service`] to keep every source file `<= 400` lines).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use lumen_ir::{Payload, ProjectIr, SegmentAnchor, TrackKind, segment_timeline_length};
use lumen_media::{PcmMono, parse_pcm_mono};
use serde::Serialize;
use thiserror::Error;

pub const EXPORT_AUDIO_SAMPLE_RATE: u32 = 48_000;
pub const EXPORT_AUDIO_CHANNELS: u16 = 2;
const AUDIO_CHUNK_FRAMES: usize = 4_800; // 100 ms @ 48 kHz
/// Audio muxed this far ahead of the current video frame. `AVAssetWriter` (macOS) stalls
/// its interleaving without a lead; Media Foundation needs none, so it stays 0 there.
pub(crate) const AUDIO_LEAD_US: i64 = if cfg!(target_os = "macos") {
    200_000
} else {
    0
};

#[derive(Debug, Error)]
pub enum ExportError {
    #[error("export failed: {0}")]
    Failed(String),
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ExportStageTimings {
    pub setup_secs: f64,
    pub decode_active_secs: f64,
    pub gpu_active_secs: f64,
    pub encode_active_secs: f64,
    pub finalize_secs: f64,
    pub ssim_secs: f64,
}

#[derive(Debug, Clone)]
pub struct ExportResult {
    pub path: PathBuf,
    pub frames: usize,
    pub duration_us: i64,
    pub ssim_frame0: f64,
    pub encoder_backend: String,
    pub has_audio: bool,
    pub timings: ExportStageTimings,
}

#[derive(Debug, Clone)]
pub struct ExportConfig {
    pub seconds: i64,
    pub width: u32,
    pub height: u32,
    pub bitrate_bps: u32,
}

/// Pre-mixed stereo interleaved 16-bit PCM track ready for MF AAC muxing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MixedAudioTrack {
    pub sample_rate: u32,
    pub channels: u16,
    pub pcm_s16: Vec<i16>,
}

/// Mixes every audible `TrackKind::Audio` track (`m_mic`, `m_system`, etc.)
/// across `[0, total_duration_us)` respecting `gain_db`, `muted`, and `speed`.
/// Returns `None` if no audible audio samples exist.
pub fn mix_project_audio(
    project_root: &Path,
    ir: &ProjectIr,
    total_duration_us: i64,
) -> Option<MixedAudioTrack> {
    if total_duration_us <= 0 {
        return None;
    }
    let total_frames =
        ((total_duration_us as u128 * u128::from(EXPORT_AUDIO_SAMPLE_RATE)) / 1_000_000) as usize;
    if total_frames == 0 {
        return None;
    }

    let screen_origin_us = ir
        .materials
        .values()
        .find(|m| m.kind == lumen_ir::MaterialKind::ScreenVideo)
        .map_or(0_i64, |m| m.origin_us.0);
    let mut mix_mono = vec![0.0_f32; total_frames];
    let mut wav_cache: HashMap<String, Option<(i64, PcmMono)>> = HashMap::new();
    let mut any_audible = false;

    for track in &ir.tracks {
        if track.kind != TrackKind::Audio {
            continue;
        }
        let mut cursor_us = 0_i64;
        for seg in &track.segments {
            let SegmentAnchor::Media {
                material_id,
                source,
                speed,
            } = &seg.anchor
            else {
                continue;
            };
            let dur_us = segment_timeline_length(*source, *speed).max(0);
            let seg_start_us = cursor_us;
            cursor_us = cursor_us.saturating_add(dur_us);

            let Payload::Audio { gain_db, muted } = &seg.payload else {
                continue;
            };
            if *muted || dur_us == 0 {
                continue;
            }
            let pcm_opt = wav_cache.entry(material_id.clone()).or_insert_with(|| {
                let mat = ir.materials.get(material_id)?;
                let bytes = std::fs::read(project_root.join(&mat.rel_path)).ok()?;
                Some((mat.origin_us.0, parse_pcm_mono(&bytes).ok()?))
            });
            let Some((mat_origin_us, pcm)) = pcm_opt.as_ref() else {
                continue;
            };
            if pcm.sample_rate == 0 || pcm.samples.is_empty() {
                continue;
            }

            let start_idx = ((seg_start_us.max(0) as u128 * u128::from(EXPORT_AUDIO_SAMPLE_RATE))
                / 1_000_000) as usize;
            let end_idx = ((cursor_us.max(0) as u128 * u128::from(EXPORT_AUDIO_SAMPLE_RATE))
                / 1_000_000) as usize;
            let start_idx = start_idx.min(total_frames);
            let end_idx = end_idx.min(total_frames);
            if start_idx >= end_idx {
                continue;
            }

            let gain = 10.0_f32.powf(*gain_db / 20.0);
            let origin_delta_us = screen_origin_us.saturating_sub(*mat_origin_us);
            let src_start_sec = source[0].0.saturating_add(origin_delta_us) as f64 / 1_000_000.0;
            let src_rate = pcm.sample_rate as f64;
            let inv_out_rate = 1.0 / f64::from(EXPORT_AUDIO_SAMPLE_RATE);
            let max_idx = (pcm.samples.len() - 1) as f64;

            for (offset, dst) in mix_mono[start_idx..end_idx].iter_mut().enumerate() {
                let src_pos = (src_start_sec + offset as f64 * inv_out_rate * *speed) * src_rate;
                if src_pos < 0.0 || src_pos > max_idx {
                    continue;
                }
                let idx0 = src_pos.floor() as usize;
                let frac = (src_pos - idx0 as f64) as f32;
                let s0 = pcm.samples[idx0];
                let s1 = if idx0 + 1 < pcm.samples.len() {
                    pcm.samples[idx0 + 1]
                } else {
                    s0
                };
                *dst += (s0 + (s1 - s0) * frac) * gain;
            }
            any_audible = true;
        }
    }

    if !any_audible {
        return None;
    }

    let mut pcm_s16 = Vec::with_capacity(total_frames * usize::from(EXPORT_AUDIO_CHANNELS));
    for sample in mix_mono {
        let q = (sample.clamp(-1.0, 1.0) * 32_767.0).round() as i16;
        pcm_s16.push(q);
        pcm_s16.push(q);
    }
    Some(MixedAudioTrack {
        sample_rate: EXPORT_AUDIO_SAMPLE_RATE,
        channels: EXPORT_AUDIO_CHANNELS,
        pcm_s16,
    })
}

/// Feeds interleaved audio chunks into any [`lumen_media::VideoEncoder`] in
/// lockstep with video frame timestamps so muxing stays tightly interleaved.
pub(crate) struct AudioMuxCursor {
    track: MixedAudioTrack,
    next_frame: usize,
    total_frames: usize,
}

impl AudioMuxCursor {
    pub(crate) fn new(track: MixedAudioTrack) -> Self {
        let total_frames = track.pcm_s16.len() / usize::from(track.channels.max(1));
        Self {
            track,
            next_frame: 0,
            total_frames,
        }
    }

    pub(crate) fn flush_up_to(
        &mut self,
        encoder: &mut dyn lumen_media::VideoEncoder,
        video_pts_us: i64,
    ) -> Result<(), String> {
        let target_frame = ((video_pts_us.max(0) as u128 * u128::from(self.track.sample_rate))
            / 1_000_000) as usize;
        let limit = target_frame.min(self.total_frames);
        self.write_chunks_until(encoder, limit, false)
    }

    pub(crate) fn flush_remaining(
        &mut self,
        encoder: &mut dyn lumen_media::VideoEncoder,
    ) -> Result<(), String> {
        self.write_chunks_until(encoder, self.total_frames, true)
    }

    fn write_chunks_until(
        &mut self,
        encoder: &mut dyn lumen_media::VideoEncoder,
        limit: usize,
        flush_partial: bool,
    ) -> Result<(), String> {
        let ch = usize::from(self.track.channels.max(1));
        while self.next_frame < limit {
            let remaining = limit - self.next_frame;
            if !flush_partial && remaining < AUDIO_CHUNK_FRAMES {
                break;
            }
            let end_frame = (self.next_frame + AUDIO_CHUNK_FRAMES).min(limit);
            let pts_us =
                ((self.next_frame as u128 * 1_000_000) / u128::from(self.track.sample_rate)) as i64;
            let slice = &self.track.pcm_s16[self.next_frame * ch..end_frame * ch];
            encoder
                .write_audio_pcm_s16(pts_us, slice)
                .map_err(|e| format!("encode audio @ {pts_us}us: {e}"))?;
            self.next_frame = end_frame;
        }
        Ok(())
    }
}
