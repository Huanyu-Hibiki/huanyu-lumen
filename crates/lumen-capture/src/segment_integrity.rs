//! Which committed segments may enter the final concatenation (2026-12-24
//! review: unreadable segments used to be skipped silently anywhere, shifting
//! the timeline under the click telemetry).

use std::path::{Path, PathBuf};

use lumen_media::open_decoder;

use crate::CaptureError;

/// How finalize treats committed segments that no longer decode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegmentTolerance {
    /// Any unreadable segment is an error: concatenating over a gap would
    /// shift every later frame under the click telemetry.
    Strict,
    /// After a crash, a damaged *tail* may be dropped; a gap in the middle
    /// still fails.
    RecoverTail,
}

pub(crate) fn segment_is_readable(path: &Path) -> bool {
    open_decoder(path)
        .ok()
        .and_then(|mut dec| dec.read_sequential().ok().flatten())
        .is_some()
}

/// Selects the segments to concatenate under `tolerance` (2026-12-24 review:
/// the previous behaviour silently skipped unreadable segments anywhere).
pub fn select_readable_segments(
    segments: &[PathBuf],
    tolerance: SegmentTolerance,
) -> Result<Vec<PathBuf>, CaptureError> {
    let mut readable = Vec::with_capacity(segments.len());
    let mut first_bad: Option<(usize, PathBuf)> = None;
    for (idx, path) in segments.iter().enumerate() {
        if segment_is_readable(path) {
            readable.push(path.clone());
        } else if first_bad.is_none() {
            eprintln!("[lumen-capture] unreadable segment: {}", path.display());
            first_bad = Some((idx, path.clone()));
        }
    }
    match (tolerance, first_bad) {
        (SegmentTolerance::Strict, Some((_, bad))) => Err(CaptureError::Os(format!(
            "committed segment {} is unreadable; refusing to finalize over a gap",
            bad.display()
        ))),
        (SegmentTolerance::RecoverTail, Some((idx, bad))) if readable.len() != idx => {
            Err(CaptureError::Os(format!(
                "committed segment {} is unreadable with readable segments after it; \
                 refusing to recover over a gap",
                bad.display()
            )))
        }
        (_, Some((idx, _))) => {
            eprintln!(
                "[lumen-capture] recovering without {} damaged tail segment(s)",
                segments.len() - idx
            );
            Ok(readable)
        }
        (_, None) => Ok(readable),
    }
}
