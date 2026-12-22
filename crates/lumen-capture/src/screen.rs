//! `ScreenRecorder` (M3-1 slice 3): one monitor recording session — WGC frames
//! → BGRA→NV12 → MF hardware H.264. Video PTS run on a fixed cadence so the
//! MP4 timeline matches the IR's `i64` µs model; telemetry stays on the same
//! `QpcOrigin` (音画与点击遥测同步的基础)。

use std::path::Path;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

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
    pub frames_dropped: u64,
    pub width: u32,
    pub height: u32,
}

/// Records the primary monitor for `config.duration_us`. Blocking.
pub fn record_screen(
    clock: QpcClock,
    origin: QpcOrigin,
    config: &RecorderConfig,
) -> Result<RecorderStats, CaptureError> {
    let (tx, rx) = mpsc::sync_channel::<WgcFrame>(240);
    let mut capture = WinWgcCapture::start(clock, origin, tx)?;

    let fps = config.fps.max(1);
    let duration_us = config.duration_us.max(1);
    let target_frames =
        ((u128::try_from(duration_us).unwrap_or(1) * u128::from(fps)) / 1_000_000).max(1) as usize;
    let frame_pts = |idx: usize| -> i64 { (idx as i64 * 1_000_000) / i64::from(fps) };
    let session_start_us = clock.since_us(&origin);

    let mut encoder: Option<WinMfEncoder> = None;
    let (mut width, mut height) = (0_u32, 0_u32);
    let mut frames_encoded = 0_usize;
    let mut frames_captured = 0_u64;
    // The newest captured frame's NV12 bytes are cached and re-encoded on
    // ticks when the desktop is static: WGC only emits frames on change, and
    // caching avoids repeating BGRA→NV12 conversion on duplicate frames.
    let mut latest_nv12: Option<Vec<u8>> = None;

    let record_result = (|| -> Result<(), CaptureError> {
        while frames_encoded < target_frames {
            let mut newest: Option<WgcFrame> = None;
            while let Ok(frame) = rx.try_recv() {
                frames_captured += 1;
                newest = Some(frame);
            }
            if let Some(frame) = newest {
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
                            fps,
                            bitrate_bps: config.bitrate_bps,
                        },
                    )?);
                }
                if frame.width == width && frame.height == height {
                    latest_nv12 = Some(bgra_to_nv12(&frame.bgra, width as usize, height as usize));
                }
            }

            let elapsed_us = (clock.since_us(&origin) - session_start_us).max(0);
            if let Some(nv12) = latest_nv12.as_deref() {
                let cap_us = elapsed_us.min(duration_us);
                while frames_encoded < target_frames && frame_pts(frames_encoded) <= cap_us {
                    encoder
                        .as_mut()
                        .expect("encoder created above")
                        .write_frame(frame_pts(frames_encoded), nv12)?;
                    frames_encoded += 1;
                }
            }
            if elapsed_us >= duration_us || frames_encoded >= target_frames {
                break;
            }
            let next_pts = frame_pts(frames_encoded);
            let wait_us =
                (next_pts - (clock.since_us(&origin) - session_start_us)).clamp(1_000, 15_000);
            std::thread::sleep(Duration::from_micros(wait_us as u64));
        }
        Ok(())
    })();

    capture.stop();
    let frames_dropped = capture.dropped_frames();
    let capture_err = capture.last_error();
    let result = record_result.and_then(|()| match encoder.take() {
        Some(enc) => Box::new(enc)
            .finalize()
            .map_err(|e| CaptureError::Os(format!("finalize: {e}"))),
        // Zero frames: the error diagnosis below carries the context.
        None => Ok(()),
    });

    // Queue pressure health: warn when dropped frames exceed 5% (architecture §8).
    if frames_dropped > 0
        && frames_captured > 0
        && frames_dropped * 20 > (frames_captured + frames_dropped)
    {
        eprintln!(
            "[lumen-capture] capture queue drop rate >5%: {} dropped, {} captured",
            frames_dropped, frames_captured
        );
    }

    result?;
    if frames_encoded == 0 {
        if let Some(err) = capture_err {
            return Err(CaptureError::Os(format!(
                "WGC frame readback failed: {err}"
            )));
        }
        return Err(CaptureError::NoFrames(format!(
            "{} frames captured in {}µs",
            frames_captured, duration_us
        )));
    }
    Ok(RecorderStats {
        path: config.out.clone(),
        frames_encoded,
        frames_captured,
        frames_dropped,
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
