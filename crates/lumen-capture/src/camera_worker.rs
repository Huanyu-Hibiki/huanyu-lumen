//! Dedicated camera recording worker (M3-1 slice ⑤ / M3-2 slice ④): reads
//! NV12 frames from any [`CameraSource`] and writes `media/camera.active.mp4`
//! via the platform hardware encoder, atomically renaming to `media/camera.mp4`
//! on clean stop. PTS are anchored to the first frame's monotonic clock timestamp.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use lumen_media::{CameraSource, EncoderConfig, VideoEncoder, open_video_encoder};

use crate::CaptureError;
use crate::clock::{QpcClock, QpcOrigin};
use crate::finalize::RecordedCameraTrack;

pub(crate) struct CameraWorkerOutcome {
    pub(crate) track: Option<RecordedCameraTrack>,
}

pub(crate) fn run_camera_worker(
    mut source: Box<dyn CameraSource>,
    out_path: PathBuf,
    bitrate_bps: u32,
    clock: QpcClock,
    origin: QpcOrigin,
    stop: Arc<AtomicBool>,
    abort: Arc<AtomicBool>,
) -> Result<CameraWorkerOutcome, CaptureError> {
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let active_path = out_path.with_file_name("camera.active.mp4");
    let info = source.info();
    let fps = info.fps.max(1);
    let frame_pts = |idx: usize| -> i64 { (idx as i64 * 1_000_000) / i64::from(fps) };

    let mut encoder: Option<Box<dyn VideoEncoder>> = None;
    let (mut width, mut height) = (0_u32, 0_u32);
    let mut camera_origin_us = 0_i64;
    let mut frames_encoded = 0_usize;

    while !stop.load(Ordering::Acquire) {
        let Some(frame) = source.read_frame()? else {
            break;
        };
        if encoder.is_none() {
            if frame.width == 0
                || frame.height == 0
                || frame.width % 2 != 0
                || frame.height % 2 != 0
            {
                return Err(CaptureError::Os(format!(
                    "camera dims {}x{} must be non-zero even",
                    frame.width, frame.height
                )));
            }
            width = frame.width;
            height = frame.height;
            camera_origin_us = clock.since_us(&origin).max(0);
            persist_camera_meta(&out_path, camera_origin_us, fps);
            encoder = Some(open_video_encoder(
                &active_path,
                EncoderConfig {
                    width,
                    height,
                    fps,
                    bitrate_bps,
                },
                None,
            )?);
        }
        if frame.width != width || frame.height != height {
            continue;
        }
        let elapsed_us = (clock.since_us(&origin) - camera_origin_us).max(0);
        while frame_pts(frames_encoded) <= elapsed_us {
            encoder
                .as_mut()
                .expect("encoder created above")
                .write_frame(frame_pts(frames_encoded), &frame.nv12)?;
            frames_encoded += 1;
        }
    }

    if abort.load(Ordering::Acquire) {
        drop(encoder);
        return Ok(CameraWorkerOutcome { track: None });
    }
    let Some(enc) = encoder else {
        return Ok(CameraWorkerOutcome { track: None });
    };
    enc.finalize()?;
    std::fs::rename(&active_path, &out_path)?;

    let duration_us = (frames_encoded as i64 * 1_000_000) / i64::from(fps);
    Ok(CameraWorkerOutcome {
        track: Some(RecordedCameraTrack {
            rel_path: "media/camera.mp4".to_owned(),
            width,
            height,
            fps,
            duration_us,
            origin_us: camera_origin_us,
        }),
    })
}

/// Records the camera origin next to the segments so crash recovery can
/// rebuild the picture-in-picture at the right offset.
fn persist_camera_meta(out_path: &Path, origin_us: i64, fps: u32) {
    use crate::finalize::{CAMERA_META_REL, CameraMeta};
    let Some(root) = out_path.parent().and_then(Path::parent) else {
        return;
    };
    let bytes = match serde_json::to_vec(&CameraMeta { origin_us, fps }) {
        Ok(b) => b,
        Err(_) => return,
    };
    let path = root.join(CAMERA_META_REL);
    if let Err(e) = std::fs::write(&path, bytes) {
        eprintln!("[lumen-capture] camera meta not persisted: {e}");
    }
}
