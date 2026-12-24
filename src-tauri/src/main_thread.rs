//! Bounded main-thread dispatch helper so async Tauri commands can construct
//! AppKit windows or query native handles without risking an unbounded hang.

#![cfg(any(windows, target_os = "macos"))]

use std::sync::mpsc;
use std::time::Duration;

/// Default deadline for main-thread window/AppKit operations.
pub(crate) const MAIN_THREAD_TIMEOUT: Duration = Duration::from_secs(5);

/// Runs `f` on the OS/AppKit main thread and waits at most `timeout`.
pub(crate) fn run_on_main_with_timeout<T, F>(
    app: &tauri::AppHandle,
    timeout: Duration,
    f: F,
) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    let (tx, rx) = mpsc::sync_channel::<Result<T, String>>(1);
    app.run_on_main_thread(move || {
        let _ = tx.send(f());
    })
    .map_err(|e| e.to_string())?;
    match rx.recv_timeout(timeout) {
        Ok(res) => res,
        Err(mpsc::RecvTimeoutError::Timeout) => Err("main thread operation timed out".to_string()),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err("main thread channel closed".to_string()),
    }
}
