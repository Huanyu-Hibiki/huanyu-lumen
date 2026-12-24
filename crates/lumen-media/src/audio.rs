//! `AudioClock` — the master playback clock: a lock-free cpal output stream
//! consumes immutable PCM samples and advances `timeline_us`, with pause and
//! seek support for interactive editing.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AudioError {
    #[error("audio output: {0}")]
    Output(String),
}

enum ClockDriver {
    Cpal {
        _stream: cpal::Stream,
    },
    SilentWall {
        stop: Arc<AtomicBool>,
        join: Option<JoinHandle<()>>,
    },
}

impl Drop for ClockDriver {
    fn drop(&mut self) {
        if let Self::SilentWall { stop, join } = self {
            stop.store(true, Ordering::Release);
            if let Some(handle) = join.take() {
                let _ = handle.join();
            }
        }
    }
}

/// Sample-accurate playback clock fed by an output-stream callback (or a
/// silent wall-clock fallback when `muted == true` and no output device exists).
/// Dropping the clock stops the driver.
pub struct AudioClock {
    position_us: Arc<AtomicI64>,
    paused: Arc<AtomicBool>,
    seek_req: Arc<AtomicI64>,
    duration_us: i64,
    _driver: ClockDriver,
}

impl AudioClock {
    pub fn position_handle(&self) -> Arc<AtomicI64> {
        self.position_us.clone()
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Release);
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }

    pub fn duration_us(&self) -> i64 {
        self.duration_us
    }

    /// Requests a seek to `target_us` (clamped to `[0, duration_us]`) and
    /// immediately reflects the target in `position_us` even while paused.
    pub fn seek_to(&self, target_us: i64) {
        let clamped = target_us.clamp(0, self.duration_us);
        self.seek_req.store(clamped, Ordering::Release);
        self.position_us.store(clamped, Ordering::Release);
    }

    /// Starts playing immutable `samples` (mono f32, `sample_rate` Hz).
    /// Zero mutex locks are taken in the real-time audio callback.
    pub fn start(samples: Arc<[f32]>, sample_rate: u32, muted: bool) -> Result<Self, AudioError> {
        let source_len = samples.len();
        let duration_us = (source_len as i64 * 1_000_000) / i64::from(sample_rate.max(1));
        let position_us = Arc::new(AtomicI64::new(0));
        let paused = Arc::new(AtomicBool::new(false));
        let seek_req = Arc::new(AtomicI64::new(-1));

        let host = cpal::default_host();
        let Some(device) = host.default_output_device() else {
            if !muted {
                return Err(AudioError::Output("no default output device".into()));
            }
            let stop = Arc::new(AtomicBool::new(false));
            let stop_worker = Arc::clone(&stop);
            let pos_writer = Arc::clone(&position_us);
            let paused_reader = Arc::clone(&paused);
            let seek_reader = Arc::clone(&seek_req);
            let join = std::thread::Builder::new()
                .name("lumen-silent-clock".into())
                .spawn(move || {
                    let mut cur_us = 0_i64;
                    let mut last = Instant::now();
                    while !stop_worker.load(Ordering::Acquire) {
                        let req = seek_reader.swap(-1, Ordering::AcqRel);
                        if req >= 0 {
                            cur_us = req.clamp(0, duration_us);
                            pos_writer.store(cur_us, Ordering::Release);
                            last = Instant::now();
                        }
                        let now = Instant::now();
                        let delta_us = now.saturating_duration_since(last).as_micros() as i64;
                        last = now;
                        if !paused_reader.load(Ordering::Acquire) {
                            let next_us = cur_us.saturating_add(delta_us);
                            if next_us >= duration_us {
                                cur_us = duration_us;
                                pos_writer.store(duration_us, Ordering::Release);
                                paused_reader.store(true, Ordering::Release);
                            } else {
                                cur_us = next_us;
                                pos_writer.store(cur_us, Ordering::Release);
                            }
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                })
                .map_err(|e| AudioError::Output(format!("silent clock thread: {e}")))?;
            return Ok(AudioClock {
                position_us,
                paused,
                seek_req,
                duration_us,
                _driver: ClockDriver::SilentWall {
                    stop,
                    join: Some(join),
                },
            });
        };

        let config: cpal::StreamConfig = {
            let mut chosen = None;
            if let Ok(ranges) = device.supported_output_configs() {
                for range in ranges {
                    if range.min_sample_rate() <= sample_rate
                        && range.max_sample_rate() >= sample_rate
                    {
                        chosen = Some(range.with_sample_rate(sample_rate).into());
                        break;
                    }
                }
            }
            match chosen {
                Some(config) => config,
                None => {
                    let default = device
                        .default_output_config()
                        .map_err(|e| AudioError::Output(e.to_string()))?;
                    cpal::StreamConfig {
                        channels: default.channels(),
                        sample_rate: default.sample_rate(),
                        buffer_size: cpal::BufferSize::Default,
                    }
                }
            }
        };
        let out_rate = config.sample_rate;
        let channels = config.channels as usize;

        let position_writer = position_us.clone();
        let paused_reader = paused.clone();
        let seek_reader = seek_req.clone();

        let step = sample_rate as f64 / out_rate as f64;
        let mut cursor = 0.0_f64;
        let mut played_frames = 0_u64;

        let error_printer = move |e: cpal::Error| {
            eprintln!("[lumen-audio] stream error: {e}");
        };
        let stream = device
            .build_output_stream::<f32, _, _>(
                config,
                move |data: &mut [f32], _info: &cpal::OutputCallbackInfo| {
                    let req = seek_reader.swap(-1, Ordering::AcqRel);
                    if req >= 0 {
                        let clamped_us = req.clamp(0, duration_us);
                        cursor = ((clamped_us as f64 / 1_000_000.0) * sample_rate as f64)
                            .clamp(0.0, source_len as f64);
                        played_frames =
                            ((clamped_us as u128 * u128::from(out_rate)) / 1_000_000) as u64;
                        position_writer.store(clamped_us, Ordering::Release);
                    }
                    if paused_reader.load(Ordering::Relaxed) {
                        data.fill(0.0);
                        return;
                    }
                    let mut local_played = played_frames;
                    let mut reached_eof = false;
                    for out_frame in data.chunks_mut(channels.max(1)) {
                        let index = cursor as usize;
                        if index >= source_len {
                            out_frame.fill(0.0);
                            reached_eof = true;
                            continue;
                        }
                        let value = if muted { 0.0 } else { samples[index] };
                        out_frame.fill(value);
                        cursor = (cursor + step).min(source_len as f64);
                        local_played += 1;
                    }
                    played_frames = local_played;
                    if reached_eof {
                        position_writer.store(duration_us, Ordering::Release);
                        paused_reader.store(true, Ordering::Release);
                    } else {
                        let next_us = ((played_frames as i64 * 1_000_000) / out_rate.max(1) as i64)
                            .min(duration_us);
                        position_writer.store(next_us, Ordering::Release);
                    }
                },
                error_printer,
                None,
            )
            .map_err(|e| AudioError::Output(e.to_string()))?;
        stream
            .play()
            .map_err(|e| AudioError::Output(e.to_string()))?;

        Ok(AudioClock {
            position_us,
            paused,
            seek_req,
            duration_us,
            _driver: ClockDriver::Cpal { _stream: stream },
        })
    }

    pub fn position_us(&self) -> i64 {
        self.position_us.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silent_clock_auto_pauses_at_eof_and_resumes_after_seek() {
        let sample_rate = 8_000_u32;
        let samples: Arc<[f32]> = Arc::from(vec![0.0_f32; 800]); // 100 ms
        let clock = AudioClock::start(samples, sample_rate, true).expect("clock starts");
        assert_eq!(clock.duration_us(), 100_000);
        let deadline = Instant::now() + Duration::from_secs(2);
        while !clock.is_paused() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(clock.is_paused(), "clock must auto-pause at EOF");
        assert_eq!(clock.position_us(), clock.duration_us());

        clock.seek_to(0);
        clock.set_paused(false);
        assert!(!clock.is_paused());
        assert!(clock.position_us() < clock.duration_us());
    }
}
