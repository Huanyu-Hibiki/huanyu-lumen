//! Post-recording package loading and idle OCR semantic-vocabulary enrichment.

#![cfg(any(windows, target_os = "macos"))]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use lumen_capture::{DEFAULT_OCR_MAX_SAMPLES, enrich_package_with_ocr, open_native_ocr_engine};

use crate::capture_cmds::CaptureSnapshot;
use crate::playback::PlaybackSession;
use crate::timeline_session::{TimelineSession, TimelineState};

/// Opens a verified `.lumenproj` into the editor's live timeline & playback sessions.
pub fn open_project_into_editor(
    project_root: &Path,
    timeline: &Arc<Mutex<Option<TimelineSession>>>,
    playback: &Arc<Mutex<Option<PlaybackSession>>>,
    muted: bool,
) -> Result<TimelineState, String> {
    let session =
        TimelineSession::open_package_persisting(project_root).map_err(|e| e.to_string())?;
    let ir = session.ir_snapshot();
    let state = session.state();

    let next_playback = match PlaybackSession::open_project(project_root, &ir, muted) {
        Ok(mut pb) => {
            pb.set_paused(true);
            if let Err(e) = pb.start_playback() {
                eprintln!("[lumen-capture] playback prefetch start failed: {e}");
            }
            Some(pb)
        }
        Err(e) => {
            eprintln!("[lumen-capture] playback open unavailable for recorded project: {e}");
            None
        }
    };

    *timeline.lock().map_err(|e| e.to_string())? = Some(session);
    *playback.lock().map_err(|e| e.to_string())? = next_playback;
    Ok(state)
}

/// Spawns post-recording idle OCR vocabulary enrichment and updates the active
/// session's `context_fingerprint` if the same project is still open.
pub fn spawn_idle_ocr_enrichment(
    project_root: PathBuf,
    timeline: Arc<Mutex<Option<TimelineSession>>>,
    snapshot: Arc<Mutex<CaptureSnapshot>>,
    ocr_gen: Arc<AtomicU64>,
) {
    let my_gen = ocr_gen.fetch_add(1, Ordering::AcqRel) + 1;
    if let Ok(mut snap) = snapshot.lock() {
        snap.ocr_running = true;
    }
    let snap_worker = Arc::clone(&snapshot);
    let gen_worker = Arc::clone(&ocr_gen);
    let spawned = std::thread::Builder::new()
        .name("lumen-ocr-idle".into())
        .spawn(move || {
            let outcome = open_native_ocr_engine().and_then(|engine| {
                // Never persist over a newer recording / OCR generation.
                enrich_package_with_ocr(
                    &project_root,
                    engine.as_ref(),
                    DEFAULT_OCR_MAX_SAMPLES,
                    &|| gen_worker.load(Ordering::Acquire) == my_gen,
                )
            });
            match outcome {
                Ok(None) => {
                    eprintln!("[lumen-capture] idle OCR superseded; result discarded");
                }
                Ok(Some(report)) => {
                    if let Ok(mut guard) = timeline.lock()
                        && let Some(session) = guard.as_mut()
                        && session.root() == project_root
                    {
                        session.set_context_fingerprint(report.context_fingerprint);
                    }
                    if gen_worker.load(Ordering::Acquire) == my_gen
                        && let Ok(mut snap) = snap_worker.lock()
                    {
                        snap.ocr_running = false;
                        snap.ocr_terms_added = report.terms_added;
                    }
                }
                Err(e) => {
                    eprintln!("[lumen-capture] idle OCR skipped: {e}");
                    if gen_worker.load(Ordering::Acquire) == my_gen
                        && let Ok(mut snap) = snap_worker.lock()
                    {
                        snap.ocr_running = false;
                        snap.last_error = Some(format!("ocr: {e}"));
                    }
                }
            }
        });
    if let Err(e) = spawned
        && ocr_gen.load(Ordering::Acquire) == my_gen
        && let Ok(mut snap) = snapshot.lock()
    {
        snap.ocr_running = false;
        snap.last_error = Some(format!("spawn ocr: {e}"));
    }
}
