//! System audio packet writer thread for macOS ScreenCaptureKit loopback.

#![cfg(target_os = "macos")]

use std::path::PathBuf;
use std::sync::mpsc::{self, SyncSender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use lumen_media::{AudioCaptureReport, WavStreamWriter};

use crate::CaptureError;

pub(crate) const SYSTEM_AUDIO_RATE: u32 = 48_000;

/// One system-audio packet: `(capture timestamp us, interleaved stereo i16)`.
pub(crate) type SystemAudioPacket = (i64, Vec<i16>);
/// Spawned writer thread handle plus its finalize result.
pub(crate) type SystemAudioWriter = (
    SyncSender<SystemAudioPacket>,
    JoinHandle<Result<AudioCaptureReport, CaptureError>>,
);

pub(crate) struct SystemAudioConfig {
    pub(crate) out_path: PathBuf,
    pub(crate) flush_interval: Duration,
}

pub(crate) fn spawn_system_audio_writer(
    cfg: SystemAudioConfig,
) -> Result<SystemAudioWriter, CaptureError> {
    let (tx, rx): (SyncSender<SystemAudioPacket>, _) = mpsc::sync_channel(256);
    let join = std::thread::Builder::new()
        .name("lumen-sck-audio".into())
        .spawn(move || -> Result<AudioCaptureReport, CaptureError> {
            let mut wav = WavStreamWriter::create(&cfg.out_path, SYSTEM_AUDIO_RATE, 2)?;
            let mut first_origin_unclamped: Option<i64> = None;
            let mut last_cb_us = 0_i64;
            let mut last_flush = Instant::now();
            while let Ok((cb_us, pcm)) = rx.recv() {
                let frames_in = (pcm.len() / 2) as i64;
                let pkt_dur_us = (frames_in * 1_000_000) / i64::from(SYSTEM_AUDIO_RATE);
                if first_origin_unclamped.is_none() {
                    first_origin_unclamped = Some(cb_us - pkt_dur_us);
                }
                last_cb_us = cb_us;
                wav.write_i16(&pcm)?;
                if last_flush.elapsed() >= cfg.flush_interval {
                    wav.flush_header()?;
                    last_flush = Instant::now();
                }
            }
            let summary = wav.finalize()?;
            let origin = first_origin_unclamped.unwrap_or(0).max(0);
            let wall_span_us = match first_origin_unclamped {
                Some(raw_origin) => (last_cb_us - raw_origin).max(0),
                None => 0,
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
        })
        .map_err(|e| CaptureError::Os(format!("spawn sck audio writer: {e}")))?;
    Ok((tx, join))
}
