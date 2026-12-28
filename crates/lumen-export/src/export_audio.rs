//! Public export types and dual-track PCM audio mixing + muxing cursor
//! (split from [`crate::export_service`] to keep every source file `<= 400` lines).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use lumen_ir::{Payload, ProjectIr, SegmentAnchor, TrackKind, segment_timeline_length};
use lumen_media::{AudioMixClip, PcmMono, mix_clips_mono, mono_f32_to_stereo_s16, parse_pcm_mono};
use serde::Serialize;
use thiserror::Error;

pub const EXPORT_AUDIO_SAMPLE_RATE: u32 = 48_000;
pub const EXPORT_AUDIO_CHANNELS: u16 = 2;
const AUDIO_CHUNK_FRAMES: usize = 4_800; // 100 ms @ 48 kHz
/// Audio muxed this far ahead of the current video frame. `AVAssetWriter` (macOS) stalls
/// its interleaving without a lead exceeding its ~1s interleave window; Media Foundation needs none.
pub(crate) const AUDIO_LEAD_US: i64 = if cfg!(target_os = "macos") {
    1_500_000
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

struct PendingMixClip {
    timeline_start_us: i64,
    timeline_end_us: i64,
    source_start_us: i64,
    speed: f64,
    gain_db: f32,
    material_id: String,
}

/// Mixes every audible `TrackKind::Audio` track (`m_mic`, `m_system`, etc.)
/// across `[0, total_duration_us)` into clamped mono `f32` PCM at 48 kHz,
/// respecting `origin_us`, `gain_db`, `muted`, and `speed`.
/// Returns `None` if no audible audio clips exist.
pub fn mix_project_audio_mono(
    project_root: &Path,
    ir: &ProjectIr,
    total_duration_us: i64,
) -> Option<(u32, Vec<f32>)> {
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
    let mut wav_cache: HashMap<String, Option<(i64, PcmMono)>> = HashMap::new();
    let mut pending: Vec<PendingMixClip> = Vec::new();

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
            if *muted || dur_us == 0 || !speed.is_finite() || *speed <= 0.0 || !gain_db.is_finite()
            {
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
            if start_idx.min(total_frames) >= end_idx.min(total_frames) {
                continue;
            }

            let origin_delta_us = screen_origin_us.saturating_sub(*mat_origin_us);
            pending.push(PendingMixClip {
                timeline_start_us: seg_start_us,
                timeline_end_us: cursor_us,
                source_start_us: source[0].0.saturating_add(origin_delta_us),
                speed: *speed,
                gain_db: *gain_db,
                material_id: material_id.clone(),
            });
        }
    }

    if pending.is_empty() {
        return None;
    }

    let clips: Vec<AudioMixClip<'_>> = pending
        .iter()
        .filter_map(|p| {
            let (_, pcm) = wav_cache.get(&p.material_id)?.as_ref()?;
            Some(AudioMixClip {
                timeline_start_us: p.timeline_start_us,
                timeline_end_us: p.timeline_end_us,
                source_start_us: p.source_start_us,
                speed: p.speed,
                gain_db: p.gain_db,
                pcm,
            })
        })
        .collect();
    if clips.is_empty() {
        return None;
    }

    let mix_mono = mix_clips_mono(&clips, total_duration_us, EXPORT_AUDIO_SAMPLE_RATE);
    if mix_mono.is_empty() {
        return None;
    }
    Some((EXPORT_AUDIO_SAMPLE_RATE, mix_mono))
}

/// Mixes every audible `TrackKind::Audio` track (`m_mic`, `m_system`, etc.)
/// across `[0, total_duration_us)` respecting `gain_db`, `muted`, and `speed`.
/// Returns `None` if no audible audio samples exist.
pub fn mix_project_audio(
    project_root: &Path,
    ir: &ProjectIr,
    total_duration_us: i64,
) -> Option<MixedAudioTrack> {
    let (sample_rate, mix_mono) = mix_project_audio_mono(project_root, ir, total_duration_us)?;
    Some(MixedAudioTrack {
        sample_rate,
        channels: EXPORT_AUDIO_CHANNELS,
        pcm_s16: mono_f32_to_stereo_s16(&mix_mono),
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

    pub(crate) fn is_exhausted(&self) -> bool {
        self.next_frame >= self.total_frames
    }

    pub(crate) fn flush_up_to(
        &mut self,
        encoder: &mut dyn lumen_media::VideoEncoder,
        video_pts_us: i64,
    ) -> Result<(), String> {
        let target_frame = ((video_pts_us.max(0) as u128 * u128::from(self.track.sample_rate))
            / 1_000_000) as usize;
        let limit = target_frame.min(self.total_frames);
        let flush_partial = limit >= self.total_frames;
        self.write_chunks_until(encoder, limit, flush_partial)
    }

    pub(crate) fn flush_next_chunk(
        &mut self,
        encoder: &mut dyn lumen_media::VideoEncoder,
    ) -> Result<bool, String> {
        if self.next_frame >= self.total_frames {
            return Ok(false);
        }
        let end_frame = (self.next_frame + AUDIO_CHUNK_FRAMES).min(self.total_frames);
        let ch = usize::from(self.track.channels.max(1));
        let pts_us =
            ((self.next_frame as u128 * 1_000_000) / u128::from(self.track.sample_rate)) as i64;
        let slice = &self.track.pcm_s16[self.next_frame * ch..end_frame * ch];
        encoder
            .write_audio_pcm_s16(pts_us, slice)
            .map_err(|e| format!("encode audio @ {pts_us}us: {e}"))?;
        self.next_frame = end_frame;
        Ok(true)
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

/// Flushes audio ahead of `video_pts_us`, marks audio finished once exhausted,
/// and cooperatively pumps additional audio chunks whenever `video_ready()` is
/// paused while `audio_ready()` is true (breaking `AVAssetWriter` interleaving stalls).
pub(crate) fn pump_audio_before_video(
    cursor: Option<&mut AudioMuxCursor>,
    encoder: &mut dyn lumen_media::VideoEncoder,
    audio_finished: &mut bool,
    video_pts_us: i64,
) -> Result<(), String> {
    let Some(cursor) = cursor else {
        return Ok(());
    };
    if *audio_finished {
        return Ok(());
    }
    cursor.flush_up_to(encoder, video_pts_us + AUDIO_LEAD_US)?;
    if cursor.is_exhausted() {
        encoder
            .finish_audio()
            .map_err(|e| format!("finish audio: {e}"))?;
        *audio_finished = true;
        return Ok(());
    }
    while !encoder.video_ready() && !*audio_finished {
        if !encoder.audio_ready() {
            break;
        }
        if !cursor.flush_next_chunk(encoder)? {
            encoder
                .finish_audio()
                .map_err(|e| format!("finish audio: {e}"))?;
            *audio_finished = true;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumen_media::{EncoderError, VideoEncoder};

    struct InterleavingMockEncoder {
        video_ready_flag: bool,
        audio_ready_flag: bool,
        audio_chunks: usize,
        audio_finished: bool,
        unblock_after_chunks: usize,
    }

    impl VideoEncoder for InterleavingMockEncoder {
        fn write_frame(&mut self, _pts_us: i64, _nv12: &[u8]) -> Result<(), EncoderError> {
            Ok(())
        }
        fn write_audio_pcm_s16(
            &mut self,
            _pts_us: i64,
            _pcm_s16: &[i16],
        ) -> Result<(), EncoderError> {
            assert!(!self.audio_finished, "must not write audio after finish");
            self.audio_chunks += 1;
            if self.audio_chunks >= self.unblock_after_chunks {
                self.video_ready_flag = true;
            }
            Ok(())
        }
        fn video_ready(&self) -> bool {
            self.video_ready_flag
        }
        fn audio_ready(&self) -> bool {
            self.audio_ready_flag && !self.audio_finished
        }
        fn finish_audio(&mut self) -> Result<(), EncoderError> {
            self.audio_finished = true;
            self.video_ready_flag = true;
            Ok(())
        }
        fn finalize(self: Box<Self>) -> Result<(), EncoderError> {
            Ok(())
        }
    }

    #[test]
    fn cooperative_pump_breaks_video_stall_by_advancing_or_finishing_audio() {
        let track = MixedAudioTrack {
            sample_rate: 48_000,
            channels: 2,
            pcm_s16: vec![0; 48_000 * 2 * 2 + 200], // 2s + partial tail
        };
        let mut cursor = AudioMuxCursor::new(track);
        let mut enc = InterleavingMockEncoder {
            video_ready_flag: false,
            audio_ready_flag: true,
            audio_chunks: 0,
            audio_finished: false,
            unblock_after_chunks: 18,
        };
        let mut finished = false;
        pump_audio_before_video(Some(&mut cursor), &mut enc, &mut finished, 0).expect("pump");
        assert!(enc.video_ready());
        assert!(enc.audio_chunks >= 18);

        // Once remaining chunks exhaust, audio is finished idempotently.
        enc.video_ready_flag = false;
        enc.unblock_after_chunks = usize::MAX;
        pump_audio_before_video(Some(&mut cursor), &mut enc, &mut finished, 1_100_000)
            .expect("pump to finish");
        assert!(finished);
        assert!(enc.audio_finished);
        assert!(cursor.is_exhausted());
    }
}
