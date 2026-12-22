//! `ScreenRecorder` (M3-1 slice 3): one monitor recording session — WGC frames
//! → BGRA→NV12 → MF hardware H.264. Video PTS run on a fixed cadence so the
//! MP4 timeline matches the IR's `i64` µs model; telemetry stays on the same
//! `QpcOrigin` (音画与点击遥测同步的基础)。

use std::path::Path;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use lumen_media::{EncoderConfig, VideoEncoder, WinMfEncoder, color::bgra_to_nv12};

use crate::CaptureError;
use crate::clock::{QpcClock, QpcOrigin};
use crate::wgc::{WgcFrame, WinWgcCapture};

pub struct RecorderConfig {
    pub out: PathBuf,
    pub fps: u32,
    pub bitrate_bps: u32,
    pub duration_us: i64,
}

pub struct RecorderStats {
    pub path: PathBuf,
    pub frames_encoded: usize,
    pub frames_captured: u64,
    pub width: u32,
    pub height: u32,
}

/// Records the primary monitor for `config.duration_us`. Blocking.
pub fn record_screen(
    clock: QpcClock,
    origin: QpcOrigin,
    config: &RecorderConfig,
) -> Result<RecorderStats, CaptureError> {
    let (tx, rx) = mpsc::channel::<WgcFrame>();
    let capture = WinWgcCapture::start(clock, origin, tx)?;

    let tick = Duration::from_micros(1_000_000 / u64::from(config.fps.max(1)));
    let deadline = Instant::now()
        + Duration::from_micros(u64::try_from(config.duration_us.max(1)).unwrap_or(1));

    let mut encoder: Option<WinMfEncoder> = None;
    let (mut width, mut height) = (0_u32, 0_u32);
    let mut pts_us = 0_i64;
    let period_us = 1_000_000 / i64::from(config.fps.max(1));
    let mut frames_encoded = 0_usize;
    let mut frames_captured = 0_u64;
    // The newest captured frame is re-encoded on every tick until a new one
    // arrives: WGC only delivers frames when the screen CHANGES (a still
    // desktop produces no events), and the MP4 timeline must stay
    // cadence-complete regardless. Re-encoding a duplicate is nearly free for
    // the hardware encoder (skip blocks).
    let mut latest: Option<WgcFrame> = None;

    let record_result = (|| -> Result<(), CaptureError> {
        while Instant::now() < deadline {
            let tick_start = Instant::now();

            while let Ok(frame) = rx.try_recv() {
                frames_captured += 1;
                latest = Some(frame);
            }
            if let Some(frame) = latest.as_ref() {
                if encoder.is_none() {
                    if frame.width % 2 != 0 || frame.height % 2 != 0 {
                        return Err(CaptureError::Os(format!(
                            "capture dimensions {}x{} are odd; NV12 needs even dims",
                            frame.width, frame.height
                        )));
                    }
                    width = frame.width;
                    height = frame.height;
                    encoder = Some(WinMfEncoder::create(
                        &config.out,
                        EncoderConfig {
                            width,
                            height,
                            fps: config.fps,
                            bitrate_bps: config.bitrate_bps,
                        },
                    )?);
                }
                let nv12 = bgra_to_nv12(&frame.bgra, width as usize, height as usize);
                encoder
                    .as_mut()
                    .expect("encoder created above")
                    .write_frame(pts_us, &nv12)?;
                pts_us += period_us;
                frames_encoded += 1;
            }

            let work = tick_start.elapsed();
            let budget = tick.saturating_sub(work);
            if !budget.is_zero() {
                std::thread::sleep(budget);
            }
        }
        Ok(())
    })();

    capture.stop();
    let result = record_result.and_then(|()| match encoder.take() {
        Some(enc) => Box::new(enc)
            .finalize()
            .map_err(|e| CaptureError::Os(format!("finalize: {e}"))),
        // Zero frames: the NoFrames diagnosis below carries the context.
        None => Ok(()),
    });

    // Frame-supply health: capture under-delivery is a warning (E gate:
    // 丢帧 > 5% 告警), the MP4 itself is still cadence-complete.
    let expected = u64::try_from(config.duration_us.max(0) / period_us).unwrap_or(0);
    if expected > 0 && frames_captured * 20 < expected * 19 {
        eprintln!(
            "[lumen-capture] capture under-delivery: {} frames captured, ~{} expected (>5% dropped)",
            frames_captured, expected
        );
    }

    result?;
    if frames_encoded == 0 {
        return Err(CaptureError::NoFrames(format!(
            "{} frames captured in {}µs (WGC delivery blocked in this context)",
            frames_captured, config.duration_us
        )));
    }
    Ok(RecorderStats {
        path: config.out.clone(),
        frames_encoded,
        frames_captured,
        width,
        height,
    })
}

/// Ensures the parent directory of the target MP4 exists (recorder sessions
/// write into a fresh `.lumenproj` layout; slice ④ owns the full assembly).
pub fn ensure_parent(path: &Path) -> Result<(), CaptureError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    Ok(())
}
