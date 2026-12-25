//! Unified dual-track variable-speed preview audio construction and live clock
//! rebuild (V2-5, split from [`crate::playback`] to keep every file `<= 400` lines).

use std::path::Path;
use std::sync::Arc;
#[cfg(any(windows, target_os = "macos"))]
use std::sync::Mutex;

use crate::playback::PlaybackSession;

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
        let new_duration_us = lumen_ir::timeline_duration(ir).0.max(1);
        let (samples, sample_rate) = build_project_audio_buffer(&root, ir, new_duration_us);
        let was_paused = self.clock.is_paused();
        let prev_pos = self.position_us().clamp(0, new_duration_us);
        let new_clock = lumen_media::AudioClock::start(Arc::from(samples), sample_rate, self.muted)
            .map_err(|e| e.to_string())?;
        new_clock.set_paused(was_paused);
        new_clock.seek_to(prev_pos);
        let new_pos_handle = new_clock.position_handle();
        self.engine
            .start_playback(new_pos_handle.clone())
            .map_err(|e| e.to_string())?;
        self.clock = new_clock;
        self.pos_handle = new_pos_handle;
        self.duration_us = new_duration_us;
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
            if let Some(session) = guard.as_mut()
                && let Err(e) = session.sync_audio_from_ir(ir)
            {
                eprintln!("[lumen] audio sync failed: {e}");
            }
        }
        Err(e) => eprintln!("[lumen] audio sync skipped (playback lock poisoned): {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumen_ir::{
        Background, BackgroundKind, Canvas, CursorStyle, Material, MaterialKind, Payload,
        ProjectIr, Segment, SegmentAnchor, Telemetry, TimeUs, Track, TrackKind, Transcript,
    };
    use lumen_media::{DecodedFrame, DecoderError, DecoderInfo, FrameDecoder, PlaybackEngine};
    use std::collections::BTreeMap;

    struct DummyDecoder(DecoderInfo);

    impl FrameDecoder for DummyDecoder {
        fn info(&self) -> &DecoderInfo {
            &self.0
        }

        fn seek_and_read(&mut self, t_us: i64) -> Result<DecodedFrame, DecoderError> {
            Ok(DecodedFrame {
                width: 2,
                height: 2,
                y: vec![16; 4],
                y_stride: 2,
                uv: vec![128; 2],
                uv_stride: 2,
                pts_us: t_us,
            })
        }

        fn read_sequential(&mut self) -> Result<Option<DecodedFrame>, DecoderError> {
            Ok(None)
        }
    }

    fn make_ir(duration_us: i64) -> ProjectIr {
        let mut materials = BTreeMap::new();
        materials.insert(
            "m_screen".into(),
            Material {
                kind: MaterialKind::ScreenVideo,
                rel_path: "media/screen.mp4".into(),
                duration_us: TimeUs(duration_us),
                origin_us: TimeUs(0),
                width: Some(2),
                height: Some(2),
                sample_rate: None,
                channels: None,
                has_cursor_baked: Some(false),
            },
        );
        ProjectIr {
            schema_version: 2,
            project_id: "sync_test".into(),
            canvas: Canvas {
                width: 2,
                height: 2,
                fps: 60,
                aspect: "16:9".into(),
                framing_mode: None,
                background: Background {
                    kind: BackgroundKind::Gradient,
                    angle_deg: 135,
                    stops: vec!["#000000".into(), "#000000".into()],
                },
                padding_ratio: 0.0,
                corner_radius_px: 0.0,
                shadow_intensity: 0.0,
            },
            telemetry: Telemetry {
                input: "telemetry/input.jsonl".into(),
                semantic: "telemetry/semantic.jsonl".into(),
            },
            transcript: Transcript {
                rel_path: "transcript/words.json".into(),
                model: "none".into(),
                engine: "none".into(),
            },
            cursor: CursorStyle {
                visible: false,
                smoothing: 0.5,
                size_scale: 1.0,
                click_ripple: false,
            },
            markers: Vec::new(),
            materials,
            tracks: vec![Track {
                id: "t_main".into(),
                kind: TrackKind::MainVideo,
                segments: vec![Segment {
                    id: "s_main".into(),
                    anchor: SegmentAnchor::Media {
                        material_id: "m_screen".into(),
                        source: [TimeUs(0), TimeUs(duration_us)],
                        speed: 1.0,
                    },
                    payload: Payload::Plain,
                }],
            }],
        }
    }

    fn make_session(duration_us: i64, project_root: Option<std::path::PathBuf>) -> PlaybackSession {
        let dec = DummyDecoder(DecoderInfo {
            width: 2,
            height: 2,
            duration_us,
        });
        let engine = PlaybackEngine::new(Box::new(dec));
        let samples: Arc<[f32]> = Arc::from(vec![0.0_f32; 48_000]);
        let clock = lumen_media::AudioClock::start(samples, 48_000, true).expect("clock starts");
        let pos_handle = clock.position_handle();
        PlaybackSession {
            engine,
            clock,
            duration_us,
            pos_handle,
            project_root,
            muted: true,
            generation: 1,
        }
    }

    #[test]
    fn sync_audio_from_ir_preserves_pause_and_clamps_position() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let mut no_root = make_session(1_000_000, None);
        no_root.set_paused(true);
        no_root.seek_to(400_000);
        no_root
            .sync_audio_from_ir(&make_ir(200_000))
            .expect("noop without root");
        assert_eq!(no_root.duration_us(), 1_000_000);
        assert_eq!(no_root.position_us(), 400_000);

        let mut session = make_session(1_000_000, Some(tmp.path().to_path_buf()));
        session.set_paused(true);
        session.seek_to(800_000);
        session
            .sync_audio_from_ir(&make_ir(500_000))
            .expect("sync shrinks and clamps");
        assert!(session.is_paused());
        assert_eq!(session.duration_us(), 500_000);
        assert_eq!(session.position_us(), 500_000);

        session.set_paused(false);
        session.seek_to(100_000);
        session
            .sync_audio_from_ir(&make_ir(700_000))
            .expect("sync keeps running state");
        assert!(!session.is_paused());
        assert_eq!(session.duration_us(), 700_000);
        assert!((session.position_us() - 100_000).abs() <= 50_000);
    }
}
