//! Unified dual-track variable-speed preview audio construction and live clock
//! rebuild (V2-5, split from [`crate::playback`] to keep every file `<= 400` lines).

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::Arc;
#[cfg(any(windows, target_os = "macos"))]
use std::sync::Mutex;

use lumen_ir::{MaterialKind, Payload, SegmentAnchor, TrackKind};

use crate::playback::PlaybackSession;

/// Computes a signature over every IR field that affects the mixed preview
/// audio buffer (`TrackKind::MainVideo`, `TrackKind::Audio`, referenced material
/// `(rel_path, origin_us)`, and `screen_origin_us`) so non-audio edits and
/// undos (subtitles, zoom cues, canvas aspect) skip reloading & resampling WAVs.
pub(crate) fn audio_projection_signature(ir: &lumen_ir::ProjectIr) -> u64 {
    let mut h = DefaultHasher::new();
    let screen_origin_us = ir
        .materials
        .values()
        .find(|m| m.kind == MaterialKind::ScreenVideo)
        .map_or(0_i64, |m| m.origin_us.0);
    screen_origin_us.hash(&mut h);
    lumen_ir::timeline_duration(ir).0.hash(&mut h);
    for track in &ir.tracks {
        let kind_tag = match track.kind {
            TrackKind::MainVideo => 0_u8,
            TrackKind::Audio => 1_u8,
            _ => continue,
        };
        kind_tag.hash(&mut h);
        track.id.hash(&mut h);
        track.segments.len().hash(&mut h);
        for seg in &track.segments {
            seg.id.hash(&mut h);
            match &seg.anchor {
                SegmentAnchor::Media {
                    material_id,
                    source,
                    speed,
                } => {
                    0_u8.hash(&mut h);
                    material_id.hash(&mut h);
                    source[0].0.hash(&mut h);
                    source[1].0.hash(&mut h);
                    speed.to_bits().hash(&mut h);
                    ir.materials
                        .get(material_id)
                        .map(|m| (m.rel_path.as_str(), m.origin_us.0))
                        .hash(&mut h);
                }
                SegmentAnchor::Derived { anchor } => {
                    1_u8.hash(&mut h);
                    anchor.material_id.hash(&mut h);
                    anchor.source[0].0.hash(&mut h);
                    anchor.source[1].0.hash(&mut h);
                }
            }
            match &seg.payload {
                Payload::Audio { gain_db, muted } => {
                    1_u8.hash(&mut h);
                    gain_db.to_bits().hash(&mut h);
                    muted.hash(&mut h);
                }
                _ => 0_u8.hash(&mut h),
            }
        }
    }
    h.finish()
}

/// Builds the mono `f32` preview buffer for `ir` using the exact same mixer as
/// export (`lumen_export::export_audio::mix_project_audio_mono`), falling back
/// to a silent 48 kHz buffer of at least 480 samples when no audible track exists.
pub(crate) fn build_project_audio_buffer(
    project_root: &Path,
    ir: &lumen_ir::ProjectIr,
    duration_us: i64,
) -> (Vec<f32>, u32) {
    let safe_dur = duration_us.max(1);
    if let Some((sample_rate, mut samples)) =
        lumen_export::export_audio::mix_project_audio_mono(project_root, ir, safe_dur)
    {
        let target_len =
            ((safe_dur as u128 * u128::from(sample_rate)) / 1_000_000).max(480) as usize;
        if samples.len() < target_len {
            samples.resize(target_len, 0.0);
        }
        return (samples, sample_rate);
    }
    let sample_rate = lumen_export::export_audio::EXPORT_AUDIO_SAMPLE_RATE;
    let target_len = ((safe_dur as u128 * u128::from(sample_rate)) / 1_000_000).max(480) as usize;
    (vec![0.0_f32; target_len], sample_rate)
}

impl PlaybackSession {
    /// Rebuilds the mixed preview audio clock from `ir` while preserving pause
    /// state, mute setting, and clamped playhead position, then rebinds the
    /// decode prefetch worker to the new clock handle.
    pub fn sync_audio_from_ir(&mut self, ir: &lumen_ir::ProjectIr) -> Result<(), String> {
        let Some(root) = self.project_root.clone() else {
            return Ok(());
        };
        let sig = audio_projection_signature(ir);
        if self.last_audio_sig == Some(sig) {
            return Ok(());
        }
        let new_duration_us = lumen_ir::timeline_duration(ir).0.max(1);
        let (samples, sample_rate) = build_project_audio_buffer(&root, ir, new_duration_us);
        let was_paused = self.clock.is_paused();
        let prev_pos = self.position_us().clamp(0, new_duration_us);
        let new_clock = lumen_media::AudioClock::start(Arc::from(samples), sample_rate, self.muted)
            .map_err(|e| e.to_string())?;
        new_clock.set_paused(true);
        new_clock.seek_to(prev_pos);
        let new_pos_handle = new_clock.position_handle();
        self.engine
            .start_playback(new_pos_handle.clone())
            .map_err(|e| e.to_string())?;
        new_clock.set_paused(was_paused);
        self.clock = new_clock;
        self.pos_handle = new_pos_handle;
        self.duration_us = new_duration_us;
        self.last_audio_sig = Some(sig);
        Ok(())
    }
}

/// Rebuilds the active playback session's audio buffer from a freshly cloned IR
/// snapshot. Callers MUST drop any `timeline` lock before invoking this helper.
#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn sync_playback_audio(
    playback: &Mutex<Option<PlaybackSession>>,
    ir: &lumen_ir::ProjectIr,
) {
    match playback.lock() {
        Ok(mut guard) => {
            if let Some(session) = guard.as_mut() {
                if let Err(e) = session.sync_audio_from_ir(ir) {
                    eprintln!("[lumen] audio sync failed: {e}");
                }
            }
        }
        Err(e) => eprintln!("[lumen] audio sync skipped (playback lock poisoned): {e}"),
    }
}

#[cfg(test)]
#[path = "playback_audio_tests.rs"]
mod tests;
