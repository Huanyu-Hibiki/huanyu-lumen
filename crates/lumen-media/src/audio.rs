//! `AudioClock` — the master playback clock: a cpal output stream consumes
//! PCM samples and advances the single `timeline_us` (plan §3 M1-2; the
//! video pipeline presents against it, decision: audio is the master).

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AudioError {
    #[error("audio output: {0}")]
    Output(String),
}

/// Sample-accurate playback clock fed by an output-stream callback.
/// Dropping the clock stops the stream.
pub struct AudioClock {
    position_us: Arc<AtomicI64>,
    _stream: cpal::Stream,
}

impl AudioClock {
    /// Shareable handle: the shell keeps one to read the clock from other
    /// threads (timeline playhead).
    pub fn position_handle(&self) -> Arc<AtomicI64> {
        self.position_us.clone()
    }
    /// Starts playing `samples` (mono f32, `sample_rate` Hz) on the default
    /// output device. The device is requested at the source rate when it
    /// supports it; otherwise fractional-cursor linear stepping resamples.
    /// `muted` keeps the clock running while writing silence — used by the
    /// unattended diagnostics protocol. The clock saturates at EOF.
    pub fn start(
        samples: Arc<Mutex<Vec<f32>>>,
        sample_rate: u32,
        muted: bool,
    ) -> Result<Self, AudioError> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or_else(|| AudioError::Output("no default output device".into()))?;

        // Prefer an output configuration at the source rate (no resample).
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

        let position_us = Arc::new(AtomicI64::new(0));
        let position_writer = position_us.clone();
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
                    let source = samples.lock().expect("source samples lock");
                    let source_len = source.len();
                    let mut local_played = played_frames;
                    for out_frame in data.chunks_mut(channels.max(1)) {
                        let index = cursor as usize;
                        if index >= source_len {
                            // EOF: silence, and the clock saturates at the end.
                            for channel in out_frame.iter_mut() {
                                *channel = 0.0;
                            }
                            continue;
                        }
                        let value = if muted { 0.0 } else { source[index] };
                        for channel in out_frame.iter_mut() {
                            *channel = value;
                        }
                        cursor = (cursor + step).min(source_len as f64);
                        local_played += 1;
                    }
                    played_frames = local_played;
                    position_writer.store(
                        (played_frames as i64 * 1_000_000) / out_rate.max(1) as i64,
                        Ordering::Release,
                    );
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
            _stream: stream,
        })
    }

    /// Position of the playback head in microseconds (saturates at EOF).
    pub fn position_us(&self) -> i64 {
        self.position_us.load(Ordering::Acquire)
    }
}
