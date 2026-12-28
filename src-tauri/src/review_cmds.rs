//! Agent proposal review-bar IPC (M2-4): the App-side half of the staged
//! proposal handoff. `lumen plan submit` writes `proposal/pending.json` inside
//! the package; these commands surface it in the review bar, lazily stage it
//! into the session, and land or drop it on the user's decision.

#[cfg(any(windows, target_os = "macos"))]
use crate::AppState;
#[cfg(any(windows, target_os = "macos"))]
use crate::timeline_session::{PendingSummary, TimelineState};

/// Poll-friendly snapshot: lazily stages any proposal the CLI submitted (even
/// while the App is running) and reports the pending summary, or `None`.
#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn timeline_pending_proposal(
    state: tauri::State<'_, AppState>,
) -> Result<Option<PendingSummary>, String> {
    let mut guard = state.timeline.lock().expect("timeline lock");
    let session = guard.as_mut().ok_or("timeline session unavailable")?;
    session
        .stage_pending_from_store()
        .map_err(|e| e.to_string())?;
    session.pending_summary().map_err(|e| e.to_string())
}

/// Applies the pending proposal as exactly one undo step and persists the IR.
#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn timeline_accept_proposal(
    state: tauri::State<'_, AppState>,
) -> Result<TimelineState, String> {
    let (ir_opt, st) = {
        let mut guard = state.timeline.lock().expect("timeline lock");
        let session = guard.as_mut().ok_or("timeline session unavailable")?;
        let before_sig = crate::playback_audio::audio_projection_signature(session.session_ir());
        let (_, st) = session.accept_pending().map_err(|e| e.to_string())?;
        let after_sig = crate::playback_audio::audio_projection_signature(session.session_ir());
        let ir = (before_sig != after_sig).then(|| session.ir_snapshot());
        (ir, st)
    };
    if let Some(ir) = ir_opt {
        crate::playback_audio::sync_playback_audio(&state.playback, &ir);
    }
    Ok(st)
}

/// Drops the pending proposal; the IR is untouched.
#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn timeline_reject_proposal(
    state: tauri::State<'_, AppState>,
) -> Result<TimelineState, String> {
    let mut guard = state.timeline.lock().expect("timeline lock");
    let session = guard.as_mut().ok_or("timeline session unavailable")?;
    session.reject_pending().map_err(|e| e.to_string())
}
