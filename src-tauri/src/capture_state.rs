//! Recording state machine shared by `capture_cmds` (start / stop) and
//! `hud_cmds` (close). Kept free of `tauri::State` so every transition is
//! unit-testable without an app instance.
//!
//! Lifecycle: [`CaptureState::reserve_start`] flips `recording` *before* the
//! blocking `RecordingSession::start` runs, so a `capture_stop` that arrives
//! while the session is still starting must wait for it instead of reporting
//! "no active recording" (2026-12-24 review Must Fix).

use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;

use lumen_capture::RecordingSession;

#[derive(Debug, Clone, Default, Serialize)]
pub struct CaptureSnapshot {
    pub recording: bool,
    pub finalizing: bool,
    pub ocr_running: bool,
    pub elapsed_us: i64,
    pub project_dir: Option<String>,
    pub zoom_cues: usize,
    pub step_cues: usize,
    pub ocr_terms_added: usize,
    pub last_error: Option<String>,
}

pub(crate) struct ActiveCapture {
    pub session: RecordingSession,
    pub project_dir: std::path::PathBuf,
}

pub struct CaptureState {
    active: Arc<Mutex<Option<ActiveCapture>>>,
    snapshot: Arc<Mutex<CaptureSnapshot>>,
    started_at: Arc<Mutex<Option<Instant>>>,
    ocr_gen: Arc<AtomicU64>,
}

impl Default for CaptureState {
    fn default() -> Self {
        Self {
            active: Arc::new(Mutex::new(None)),
            snapshot: Arc::new(Mutex::new(CaptureSnapshot::default())),
            started_at: Arc::new(Mutex::new(None)),
            ocr_gen: Arc::new(AtomicU64::new(0)),
        }
    }
}

pub(crate) fn clear_recording_with_error(snapshot: &Mutex<CaptureSnapshot>, msg: String) -> String {
    if let Ok(mut snap) = snapshot.lock() {
        snap.recording = false;
        snap.finalizing = false;
        snap.last_error = Some(msg.clone());
    }
    msg
}

/// Closing the HUD while a recording is starting, running or finalising would
/// leave the capture running with no way to stop it.
pub(crate) fn ensure_idle_for_close(snapshot: &CaptureSnapshot) -> Result<(), String> {
    if snapshot.recording || snapshot.finalizing {
        return Err("recording in progress; stop the recording first".into());
    }
    Ok(())
}

/// How long `capture_stop` waits for an in-flight `RecordingSession::start`
/// before giving up. Starting can involve a TCC permission prompt, so this is
/// generous; the HUD keeps showing "finalising" meanwhile.
pub(crate) const STOP_WAIT_LIMIT: Duration = Duration::from_secs(30);

/// Takes the active capture for the stop path, waiting while a reserved start
/// is still running (`recording == true`, nothing installed yet).
///
/// Lock order `active` → `snapshot` mirrors [`CaptureState::reserve_start`].
pub(crate) fn take_when_ready<T>(
    active: &Mutex<Option<T>>,
    snapshot: &Mutex<CaptureSnapshot>,
    poll: Duration,
    limit: Duration,
) -> Result<T, String> {
    let started = Instant::now();
    loop {
        let mut active_guard = active.lock().map_err(|e| e.to_string())?;
        let recording = snapshot.lock().map_err(|e| e.to_string())?.recording;
        if let Some(item) = active_guard.take() {
            return Ok(item);
        }
        drop(active_guard);
        if !recording {
            return Err("no active recording".into());
        }
        if started.elapsed() >= limit {
            return Err("recording is still starting; try again".into());
        }
        std::thread::sleep(poll);
    }
}

impl CaptureState {
    pub fn snapshot(&self) -> CaptureSnapshot {
        let mut snap = self.snapshot.lock().map(|s| s.clone()).unwrap_or_default();
        if snap.recording {
            snap.elapsed_us = self.started_at.lock().ok().and_then(|t| *t).map_or(0, |t| {
                i64::try_from(t.elapsed().as_micros()).unwrap_or(i64::MAX)
            });
        }
        snap
    }

    pub(crate) fn snapshot_mutex(&self) -> Arc<Mutex<CaptureSnapshot>> {
        Arc::clone(&self.snapshot)
    }

    pub(crate) fn ocr_gen(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.ocr_gen)
    }

    /// Reserves the recording slot before the blocking start is spawned.
    pub(crate) fn reserve_start(&self) -> Result<(), String> {
        let active_guard = self.active.lock().map_err(|e| e.to_string())?;
        if active_guard.is_some() {
            return Err("recording already in progress".into());
        }
        let mut snap = self.snapshot.lock().map_err(|e| e.to_string())?;
        if snap.recording || snap.finalizing {
            return Err("recording or finalization already in progress".into());
        }
        snap.recording = true;
        snap.last_error = None;
        Ok(())
    }

    pub(crate) fn install(
        &self,
        active: ActiveCapture,
        snapshot: CaptureSnapshot,
    ) -> Result<(), String> {
        if let Ok(mut t) = self.started_at.lock() {
            *t = Some(Instant::now());
        }
        *self.snapshot.lock().map_err(|e| e.to_string())? = snapshot;
        *self.active.lock().map_err(|e| e.to_string())? = Some(active);
        Ok(())
    }

    pub(crate) fn active_mutex(&self) -> Arc<Mutex<Option<ActiveCapture>>> {
        Arc::clone(&self.active)
    }

    pub(crate) fn set_snapshot(&self, snapshot: CaptureSnapshot) -> Result<(), String> {
        *self.snapshot.lock().map_err(|e| e.to_string())? = snapshot;
        Ok(())
    }

    /// Clears the in-flight flags and records `msg` as the last error.
    pub(crate) fn fail(&self, msg: String) -> String {
        if let Ok(mut t) = self.started_at.lock() {
            *t = None;
        }
        clear_recording_with_error(&self.snapshot, msg)
    }

    /// Marks the reserved slot as finalising once the session has been taken.
    pub(crate) fn begin_finalize(&self) -> Result<(), String> {
        if let Ok(mut t) = self.started_at.lock() {
            *t = None;
        }
        let mut snap = self.snapshot.lock().map_err(|e| e.to_string())?;
        snap.recording = false;
        snap.finalizing = true;
        snap.elapsed_us = 0;
        snap.last_error = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reserved() -> CaptureState {
        let state = CaptureState::default();
        state.reserve_start().unwrap();
        state
    }

    fn take<T>(state: &CaptureState, limit: Duration) -> Result<T, String> {
        let active: Arc<Mutex<Option<T>>> = Arc::new(Mutex::new(None));
        take_when_ready(
            &active,
            &state.snapshot_mutex(),
            Duration::from_millis(10),
            limit,
        )
    }

    #[test]
    fn reserve_twice_is_rejected() {
        let state = CaptureState::default();
        assert!(state.reserve_start().is_ok());
        assert!(state.reserve_start().is_err());
        assert!(state.snapshot().recording);
    }

    /// Red loop: a stop arriving while `RecordingSession::start` is still
    /// running must wait for the session and hand it over, not fail.
    #[test]
    fn stop_during_start_waits_for_the_session() {
        let state = reserved();
        let snapshot = state.snapshot_mutex();
        let active: Arc<Mutex<Option<&'static str>>> = Arc::new(Mutex::new(None));
        let installer = {
            let active = Arc::clone(&active);
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(150));
                *active.lock().unwrap() = Some("session");
            })
        };
        let got = take_when_ready(
            &active,
            &snapshot,
            Duration::from_millis(10),
            Duration::from_secs(2),
        );
        installer.join().unwrap();
        assert_eq!(got, Ok("session"));
    }

    #[test]
    fn stop_after_failed_start_reports_no_active_recording() {
        let state = reserved();
        clear_recording_with_error(&state.snapshot_mutex(), "start failed".into());
        let got: Result<&'static str, String> = take(&state, Duration::from_secs(1));
        assert_eq!(got, Err("no active recording".into()));
    }

    #[test]
    fn stop_gives_up_when_start_never_completes() {
        let state = reserved();
        let started = Instant::now();
        let got: Result<&'static str, String> = take(&state, Duration::from_millis(200));
        assert!(got.is_err());
        assert!(started.elapsed() >= Duration::from_millis(200));
    }

    /// Red loop: `hud_close` must be refused while a recording is in flight.
    #[test]
    fn closing_hud_is_refused_while_recording() {
        let rec = CaptureSnapshot {
            recording: true,
            ..Default::default()
        };
        assert!(ensure_idle_for_close(&rec).is_err());
        let fin = CaptureSnapshot {
            finalizing: true,
            ..Default::default()
        };
        assert!(ensure_idle_for_close(&fin).is_err());
        let idle = CaptureSnapshot::default();
        assert!(ensure_idle_for_close(&idle).is_ok());
    }
}
