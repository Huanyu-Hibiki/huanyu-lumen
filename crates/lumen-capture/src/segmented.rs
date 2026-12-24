//! Crash-safe rolling MP4 segment writer (M3-1 slice ④, architecture §8).
//!
//! Each segment records to `screen-seg-{NNN}.active.mp4` (keeping the `.mp4`
//! suffix for Media Foundation URL detection). Once `segment_duration_us` of
//! frames has been written, the encoder finalizes cleanly and atomically
//! renames the file to `screen-seg-{NNN}.mp4`. On a hard abort or crash, all
//! committed segments remain intact and independently decodable.

use std::path::{Path, PathBuf};

use lumen_media::{EncoderConfig, EncoderError, VideoEncoder};

use crate::CaptureError;

pub const DEFAULT_SEGMENT_DURATION_US: i64 = 5_000_000;

pub type SegmentEncoderFactory = Box<
    dyn Fn(&Path, EncoderConfig) -> Result<(Box<dyn VideoEncoder>, String), EncoderError> + Send,
>;

/// Native platform hardware encoder factory (Media Foundation on Windows,
/// VideoToolbox on macOS).
pub fn native_encoder_factory() -> SegmentEncoderFactory {
    Box::new(|path, cfg| {
        let enc = lumen_media::open_video_encoder(path, cfg, None)?;
        let label = enc.backend_label().to_string();
        Ok((enc, label))
    })
}

#[cfg(windows)]
pub fn mf_encoder_factory() -> SegmentEncoderFactory {
    Box::new(|path, cfg| {
        let enc = lumen_media::WinMfEncoder::create(path, cfg)?;
        let label = enc.backend_label().to_string();
        Ok((Box::new(enc), label))
    })
}

pub struct SegmentWriterConfig {
    pub segments_dir: PathBuf,
    pub encoder: EncoderConfig,
    pub segment_duration_us: i64,
}

pub struct SegmentedWriteSummary {
    pub committed: Vec<PathBuf>,
    pub total_frames: usize,
    pub backend_label: Option<String>,
}

struct ActiveSegment {
    active_path: PathBuf,
    committed_path: PathBuf,
    encoder: Box<dyn VideoEncoder>,
    frames_in_segment: usize,
}

pub struct SegmentedScreenWriter {
    segments_dir: PathBuf,
    encoder_config: EncoderConfig,
    segment_frames_cap: usize,
    factory: SegmentEncoderFactory,
    next_index: u32,
    active: Option<ActiveSegment>,
    committed: Vec<PathBuf>,
    total_frames: usize,
    backend_label: Option<String>,
}

impl SegmentedScreenWriter {
    pub fn new(
        config: SegmentWriterConfig,
        factory: SegmentEncoderFactory,
    ) -> Result<Self, CaptureError> {
        std::fs::create_dir_all(&config.segments_dir)?;
        let fps = config.encoder.fps.max(1);
        let seg_us = config.segment_duration_us.max(1);
        let segment_frames_cap =
            ((u128::try_from(seg_us).unwrap_or(1) * u128::from(fps)) / 1_000_000).max(1) as usize;
        Ok(Self {
            segments_dir: config.segments_dir,
            encoder_config: config.encoder,
            segment_frames_cap,
            factory,
            next_index: 0,
            active: None,
            committed: Vec::new(),
            total_frames: 0,
            backend_label: None,
        })
    }

    pub fn write_frame(&mut self, nv12: &[u8]) -> Result<(), CaptureError> {
        if self.active.is_none() {
            let active_path = self
                .segments_dir
                .join(format!("screen-seg-{:06}.active.mp4", self.next_index));
            let committed_path = self
                .segments_dir
                .join(format!("screen-seg-{:06}.mp4", self.next_index));
            let (encoder, label) = (self.factory)(&active_path, self.encoder_config)?;
            if self.backend_label.is_none() {
                self.backend_label = Some(label);
            }
            self.active = Some(ActiveSegment {
                active_path,
                committed_path,
                encoder,
                frames_in_segment: 0,
            });
        }
        let fps = i64::from(self.encoder_config.fps.max(1));
        let active = self.active.as_mut().expect("opened above");
        let local_pts_us = (active.frames_in_segment as i64 * 1_000_000) / fps;
        active.encoder.write_frame(local_pts_us, nv12)?;
        active.frames_in_segment += 1;
        self.total_frames += 1;
        if active.frames_in_segment >= self.segment_frames_cap {
            self.commit_active()?;
        }
        Ok(())
    }

    fn commit_active(&mut self) -> Result<(), CaptureError> {
        let Some(active) = self.active.take() else {
            return Ok(());
        };
        if active.frames_in_segment == 0 {
            let _ = std::fs::remove_file(&active.active_path);
            return Ok(());
        }
        active.encoder.finalize()?;
        std::fs::rename(&active.active_path, &active.committed_path)?;
        self.committed.push(active.committed_path);
        self.next_index += 1;
        Ok(())
    }

    /// Finalizes any open segment and returns all committed segments in order.
    pub fn finish(mut self) -> Result<SegmentedWriteSummary, CaptureError> {
        self.commit_active()?;
        Ok(SegmentedWriteSummary {
            committed: self.committed,
            total_frames: self.total_frames,
            backend_label: self.backend_label,
        })
    }

    /// Simulates a crash: drops the active encoder without finalizing or renaming.
    pub fn abort_unfinalized(mut self) -> Vec<PathBuf> {
        drop(self.active.take());
        self.committed
    }

    pub fn committed_segments(&self) -> &[PathBuf] {
        &self.committed
    }

    pub fn backend_label(&self) -> Option<&str> {
        self.backend_label.as_deref()
    }
}

/// Parses the numeric sequence index from `screen-seg-<digits>.mp4`.
fn segment_index(path: &Path) -> Option<u64> {
    let name = path.file_name()?.to_str()?;
    let stem = name.strip_prefix("screen-seg-")?.strip_suffix(".mp4")?;
    stem.parse::<u64>().ok()
}

/// Lists committed `screen-seg-*.mp4` files (excluding `.active.mp4`) in
/// numeric segment order (supports both legacy 3-digit and 6-digit indices).
pub fn list_committed_segments(segments_dir: &Path) -> Result<Vec<PathBuf>, CaptureError> {
    if !segments_dir.exists() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in std::fs::read_dir(segments_dir)? {
        let path = entry?.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if path.is_file()
            && name.starts_with("screen-seg-")
            && name.ends_with(".mp4")
            && !name.ends_with(".active.mp4")
        {
            out.push(path);
        }
    }
    out.sort_by(|a, b| {
        segment_index(a)
            .cmp(&segment_index(b))
            .then_with(|| a.cmp(b))
    });
    Ok(out)
}

/// Refuses to start a new recording into a directory that still holds
/// segments of an unrecovered earlier session: `next_index` restarts at 0 and
/// would overwrite the crash scene (2026-12-24 review).
pub fn ensure_no_unrecovered_segments(project_root: &Path) -> Result<(), CaptureError> {
    let dir = project_root.join(crate::finalize::SEGMENTS_SUBDIR);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Ok(());
    };
    let stale: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("screen-seg-") && n.ends_with(".mp4"))
        })
        .collect();
    if let Some(first) = stale.first() {
        return Err(CaptureError::Os(format!(
            "unrecovered recording segments present (e.g. {}); recover or remove them before \
             recording into this directory again",
            first.display()
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumen_media::NullEncoder;

    fn stub_factory() -> SegmentEncoderFactory {
        Box::new(|path, cfg| {
            std::fs::write(path, b"stub").map_err(|e| EncoderError::Io(e.to_string()))?;
            Ok((Box::new(NullEncoder::new(cfg)), "null-stub".to_string()))
        })
    }

    fn cfg(dir: &Path) -> SegmentWriterConfig {
        SegmentWriterConfig {
            segments_dir: dir.to_path_buf(),
            encoder: EncoderConfig {
                width: 4,
                height: 4,
                fps: 30,
                bitrate_bps: 100_000,
            },
            segment_duration_us: 1_000_000,
        }
    }

    #[test]
    fn start_is_refused_while_unrecovered_segments_exist() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join(crate::finalize::SEGMENTS_SUBDIR)).unwrap();
        std::fs::write(
            root.join(crate::finalize::SEGMENTS_SUBDIR)
                .join("screen-seg-000000.active.mp4"),
            b"x",
        )
        .unwrap();
        let err =
            ensure_no_unrecovered_segments(root).expect_err("crash scene must not be overwritten");
        assert!(
            err.to_string().contains("screen-seg-000000.active.mp4"),
            "{err}"
        );
        let fresh = tempfile::tempdir().unwrap();
        assert!(ensure_no_unrecovered_segments(fresh.path()).is_ok());
    }

    #[test]
    fn rolls_over_segments_and_commits_remainder_on_finish() {
        let dir = tempfile::tempdir().unwrap();
        let mut writer = SegmentedScreenWriter::new(cfg(dir.path()), stub_factory()).unwrap();
        let nv12 = vec![0_u8; 4 * 4 * 3 / 2];
        for _ in 0..75 {
            writer.write_frame(&nv12).unwrap();
        }
        assert_eq!(writer.committed_segments().len(), 2);
        let summary = writer.finish().unwrap();
        assert_eq!(summary.committed.len(), 3);
        assert_eq!(summary.total_frames, 75);
        assert_eq!(summary.backend_label.as_deref(), Some("null-stub"));
        assert_eq!(list_committed_segments(dir.path()).unwrap().len(), 3);
    }

    #[test]
    fn abort_excludes_trailing_active_segment() {
        let dir = tempfile::tempdir().unwrap();
        let mut writer = SegmentedScreenWriter::new(cfg(dir.path()), stub_factory()).unwrap();
        let nv12 = vec![0_u8; 4 * 4 * 3 / 2];
        for _ in 0..75 {
            writer.write_frame(&nv12).unwrap();
        }
        let committed = writer.abort_unfinalized();
        assert_eq!(committed.len(), 2);
        let listed = list_committed_segments(dir.path()).unwrap();
        assert_eq!(listed.len(), 2);
        assert!(dir.path().join("screen-seg-000002.active.mp4").exists());
    }

    #[test]
    fn list_committed_segments_orders_numeric_past_999() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "screen-seg-099.mp4",
            "screen-seg-100.mp4",
            "screen-seg-101.mp4",
            "screen-seg-999.mp4",
            "screen-seg-1000.mp4",
            "screen-seg-001001.mp4",
        ] {
            std::fs::write(dir.path().join(name), b"stub").unwrap();
        }
        let names: Vec<String> = list_committed_segments(dir.path())
            .unwrap()
            .into_iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            vec![
                "screen-seg-099.mp4",
                "screen-seg-100.mp4",
                "screen-seg-101.mp4",
                "screen-seg-999.mp4",
                "screen-seg-1000.mp4",
                "screen-seg-001001.mp4",
            ]
        );
    }
}
