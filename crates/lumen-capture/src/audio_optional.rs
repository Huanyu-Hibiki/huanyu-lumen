//! Optional audio tracks of a recording session (mic / system loopback).
//!
//! Policy: a track that *cannot* start may either fail the whole recording or
//! degrade to "track absent". The mic is optional by nature — a missing device
//! or a stream that cannot be opened (e.g. the user denied the microphone
//! permission prompt) must not block screen recording. Every other track stays
//! strict so real misconfiguration still surfaces (2026-12-24 review).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use lumen_media::{AudioCaptureError, AudioTrackKind, WasapiAudioCapture};

use crate::CaptureError;

pub(crate) fn is_degradable_audio_error(kind: AudioTrackKind, err: &AudioCaptureError) -> bool {
    match err {
        AudioCaptureError::NoDevice(_) => true,
        AudioCaptureError::Stream(_) => kind == AudioTrackKind::Mic,
        AudioCaptureError::Io(_) => false,
    }
}

pub(crate) fn start_audio_optional(
    kind: AudioTrackKind,
    path: PathBuf,
    now_us: Arc<dyn Fn() -> i64 + Send + Sync>,
    flush_every: Duration,
) -> Result<Option<WasapiAudioCapture>, CaptureError> {
    start_audio_with(kind, || {
        WasapiAudioCapture::start(kind, path, now_us, flush_every)
    })
}

fn start_audio_with<F>(
    kind: AudioTrackKind,
    start: F,
) -> Result<Option<WasapiAudioCapture>, CaptureError>
where
    F: FnOnce() -> Result<WasapiAudioCapture, AudioCaptureError>,
{
    match start() {
        Ok(cap) => Ok(Some(cap)),
        Err(e) if is_degradable_audio_error(kind, &e) => {
            eprintln!("[lumen-capture] {kind:?} unavailable, continuing without it: {e}");
            Ok(None)
        }
        Err(e) => Err(CaptureError::Audio(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn denied() -> Result<WasapiAudioCapture, AudioCaptureError> {
        Err(AudioCaptureError::Stream("permission denied".into()))
    }

    /// The HUD enables the mic by default; a user who denies the TCC prompt must
    /// still be able to record the screen.
    #[test]
    fn mic_permission_denied_degrades_to_no_mic_track() {
        let res = start_audio_with(AudioTrackKind::Mic, denied);
        assert!(matches!(res, Ok(None)), "mic must degrade to no track");
    }

    #[test]
    fn system_loopback_stream_failure_stays_strict() {
        let res = start_audio_with(AudioTrackKind::SystemLoopback, denied);
        assert!(
            matches!(res, Err(CaptureError::Audio(_))),
            "must stay strict"
        );
    }

    #[test]
    fn missing_device_degrades_for_every_kind() {
        for kind in [AudioTrackKind::Mic, AudioTrackKind::SystemLoopback] {
            assert!(is_degradable_audio_error(
                kind,
                &AudioCaptureError::NoDevice("input")
            ));
        }
    }
}
