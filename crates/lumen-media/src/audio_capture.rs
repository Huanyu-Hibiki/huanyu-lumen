//! WASAPI dual-track audio capture & crash-safe streaming WAV (M3-1 slice ⑤).
//!
//! - [`AudioTrackKind::Mic`]: default input device → 48 kHz mono PCM s16le (`media/mic.wav`).
//! - [`AudioTrackKind::SystemLoopback`]: default output device opened as an input
//!   stream (which `cpal 0.18` transparently puts in `AUDCLNT_STREAMFLAGS_LOOPBACK`
//!   mode) + silent keep-alive output stream → 48 kHz stereo PCM s16le (`media/system.wav`).
//! - Real-time callbacks never lock or touch disk; they push f32 buffers into a
//!   bounded channel (`256`) drained by a dedicated writer thread that resamples
//!   and flushes WAV headers every `flush_interval` (default 250 ms).

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, SyncSender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use thiserror::Error;

pub use crate::audio_wav::{LinearResampler, WavStreamWriter, WavWriteSummary, repair_wav_header};

pub const CAPTURE_SAMPLE_RATE: u32 = 48_000;

#[derive(Debug, Error)]
pub enum AudioCaptureError {
    #[error("no audio {0} device")]
    NoDevice(&'static str),
    #[error("audio stream: {0}")]
    Stream(String),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioTrackKind {
    Mic,
    SystemLoopback,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioCaptureReport {
    pub path: PathBuf,
    pub sample_rate: u32,
    pub channels: u16,
    pub total_frames: u64,
    pub duration_us: i64,
    pub origin_us: i64,
    pub wall_span_us: i64,
}

fn data_to_f32(data: &cpal::Data) -> Vec<f32> {
    match data.sample_format() {
        cpal::SampleFormat::F32 => data
            .as_slice::<f32>()
            .map(<[f32]>::to_vec)
            .unwrap_or_default(),
        cpal::SampleFormat::I16 => data
            .as_slice::<i16>()
            .map(|s| s.iter().map(|&v| v as f32 / i16::MAX as f32).collect())
            .unwrap_or_default(),
        cpal::SampleFormat::I32 => data
            .as_slice::<i32>()
            .map(|s| s.iter().map(|&v| v as f32 / i32::MAX as f32).collect())
            .unwrap_or_default(),
        cpal::SampleFormat::U16 => data
            .as_slice::<u16>()
            .map(|s| {
                s.iter()
                    .map(|&v| (v as f32 - 32_768.0) / 32_768.0)
                    .collect()
            })
            .unwrap_or_default(),
        cpal::SampleFormat::I24 => data
            .bytes()
            .chunks_exact(4)
            .map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32 / 8_388_608.0)
            .collect(),
        _ => Vec::new(),
    }
}

/// Active WASAPI capture stream (mic or system audio loopback).
/// All `cpal` calls execute on a dedicated control thread so the caller's COM
/// apartment is never switched to STA (which would break Media Foundation MTA).
pub struct WasapiAudioCapture {
    stop_tx: Option<SyncSender<()>>,
    control_join: Option<JoinHandle<Result<AudioCaptureReport, AudioCaptureError>>>,
}

impl WasapiAudioCapture {
    pub fn start(
        kind: AudioTrackKind,
        out_path: PathBuf,
        now_us: Arc<dyn Fn() -> i64 + Send + Sync>,
        flush_interval: Duration,
    ) -> Result<Self, AudioCaptureError> {
        let ctl_name = match kind {
            AudioTrackKind::Mic => "lumen-audio-mic-ctl",
            AudioTrackKind::SystemLoopback => "lumen-audio-sys-ctl",
        };
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), AudioCaptureError>>(1);
        let (stop_tx, stop_rx) = mpsc::sync_channel::<()>(1);
        let control_join = std::thread::Builder::new()
            .name(ctl_name.into())
            .spawn(move || {
                let mut ready = Some(ready_tx);
                let res =
                    run_audio_control(kind, out_path, now_us, flush_interval, stop_rx, &mut ready);
                if let Err(e) = res {
                    if let Some(tx) = ready.take() {
                        let _ = tx.send(Err(e));
                        return Err(AudioCaptureError::Stream("audio startup failed".into()));
                    }
                    return Err(e);
                }
                res
            })?;
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                stop_tx: Some(stop_tx),
                control_join: Some(control_join),
            }),
            Ok(Err(e)) => {
                let _ = control_join.join();
                Err(e)
            }
            Err(_) => {
                let _ = control_join.join();
                Err(AudioCaptureError::Stream(
                    "audio control thread died before ready".into(),
                ))
            }
        }
    }

    pub fn stop(mut self) -> Result<AudioCaptureReport, AudioCaptureError> {
        drop(self.stop_tx.take());
        self.control_join
            .take()
            .expect("control thread running")
            .join()
            .map_err(|_| AudioCaptureError::Stream("audio control thread panicked".into()))?
    }

    pub fn abort(mut self) {
        drop(self.stop_tx.take());
        if let Some(j) = self.control_join.take() {
            let _ = j.join();
        }
    }
}

impl Drop for WasapiAudioCapture {
    fn drop(&mut self) {
        drop(self.stop_tx.take());
        if let Some(j) = self.control_join.take() {
            let _ = j.join();
        }
    }
}

fn run_audio_control(
    kind: AudioTrackKind,
    out_path: PathBuf,
    now_us: Arc<dyn Fn() -> i64 + Send + Sync>,
    flush_interval: Duration,
    stop_rx: mpsc::Receiver<()>,
    ready_tx: &mut Option<SyncSender<Result<(), AudioCaptureError>>>,
) -> Result<AudioCaptureReport, AudioCaptureError> {
    let host = cpal::default_host();
    let (device, supported, dst_channels, thread_name) = match kind {
        AudioTrackKind::Mic => {
            let dev = host
                .default_input_device()
                .ok_or(AudioCaptureError::NoDevice("input"))?;
            let cfg = dev
                .default_input_config()
                .map_err(|e| AudioCaptureError::Stream(e.to_string()))?;
            (dev, cfg, 1_u16, "lumen-audio-mic")
        }
        AudioTrackKind::SystemLoopback => {
            #[cfg(target_os = "macos")]
            {
                return Err(AudioCaptureError::NoDevice(
                    "system loopback uses ScreenCaptureKit on macOS",
                ));
            }
            #[cfg(not(target_os = "macos"))]
            {
                let dev = host
                    .default_output_device()
                    .ok_or(AudioCaptureError::NoDevice("output"))?;
                let cfg = dev
                    .default_output_config()
                    .map_err(|e| AudioCaptureError::Stream(e.to_string()))?;
                (dev, cfg, 2_u16, "lumen-audio-sys")
            }
        }
    };
    let src_rate = supported.sample_rate();
    let src_channels = supported.channels();
    let sample_format = supported.sample_format();
    let stream_cfg = cpal::StreamConfig {
        channels: src_channels,
        sample_rate: src_rate,
        buffer_size: cpal::BufferSize::Default,
    };

    let (tx, rx): (SyncSender<(i64, Vec<f32>)>, _) = mpsc::sync_channel(256);
    let writer_join = std::thread::Builder::new().name(thread_name.into()).spawn(
        move || -> Result<AudioCaptureReport, AudioCaptureError> {
            let mut wav = WavStreamWriter::create(&out_path, CAPTURE_SAMPLE_RATE, dst_channels)?;
            let mut resampler =
                LinearResampler::new(src_rate, src_channels, CAPTURE_SAMPLE_RATE, dst_channels);
            let mut pcm = Vec::with_capacity(4096);
            let mut origin_us: Option<i64> = None;
            let mut last_cb_us = 0_i64;
            let mut last_flush = Instant::now();
            while let Ok((cb_us, buf)) = rx.recv() {
                let frames_in = (buf.len() / usize::from(src_channels.max(1))) as i64;
                let pkt_dur_us = (frames_in * 1_000_000) / i64::from(src_rate.max(1));
                if origin_us.is_none() {
                    origin_us = Some((cb_us - pkt_dur_us).max(0));
                }
                last_cb_us = cb_us;
                pcm.clear();
                resampler.process(&buf, &mut pcm);
                wav.write_i16(&pcm)?;
                if last_flush.elapsed() >= flush_interval {
                    wav.flush_header()?;
                    last_flush = Instant::now();
                }
            }
            let summary = wav.finalize()?;
            let origin = origin_us.unwrap_or(0);
            let wall_span_us = if origin_us.is_some() {
                (last_cb_us - origin).max(0)
            } else {
                0
            };
            Ok(AudioCaptureReport {
                path: summary.path,
                sample_rate: summary.sample_rate,
                channels: summary.channels,
                total_frames: summary.total_frames,
                duration_us: summary.duration_us,
                origin_us: origin,
                wall_span_us,
            })
        },
    )?;

    let keepalive_stream = if kind == AudioTrackKind::SystemLoopback {
        let s = device
            .build_output_stream_raw(stream_cfg, sample_format, |_, _| {}, |_| {}, None)
            .map_err(|e| AudioCaptureError::Stream(format!("loopback keepalive: {e}")))?;
        s.play()
            .map_err(|e| AudioCaptureError::Stream(format!("keepalive play: {e}")))?;
        Some(s)
    } else {
        None
    };

    let cb_clock = Arc::clone(&now_us);
    let input_stream = device
        .build_input_stream_raw(
            stream_cfg,
            sample_format,
            move |data: &cpal::Data, _info: &cpal::InputCallbackInfo| {
                let cb_us = cb_clock();
                let samples = data_to_f32(data);
                if !samples.is_empty() {
                    let _ = tx.try_send((cb_us, samples));
                }
            },
            |e| eprintln!("[lumen-audio] capture error: {e}"),
            None,
        )
        .map_err(|e| AudioCaptureError::Stream(e.to_string()))?;
    input_stream
        .play()
        .map_err(|e| AudioCaptureError::Stream(e.to_string()))?;

    if let Some(tx) = ready_tx.take() {
        let _ = tx.send(Ok(()));
    }
    let _ = stop_rx.recv();
    drop(input_stream);
    drop(keepalive_stream);
    writer_join
        .join()
        .map_err(|_| AudioCaptureError::Stream("audio writer panicked".into()))?
}
