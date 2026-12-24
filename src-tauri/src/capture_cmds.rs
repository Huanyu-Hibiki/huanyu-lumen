//! Tauri IPC commands for live recording (Windows M3-1 slice ⑥ / macOS M3-2 slice ④):
//! excludes the app window during recording, finalizes the `.lumenproj` on stop,
//! auto-opens it into the editor, and triggers background idle OCR enrichment.

#![cfg(any(windows, target_os = "macos"))]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use lumen_capture::{
    DEFAULT_OCR_MAX_SAMPLES, RecordingSession, SessionConfig, enrich_package_with_ocr,
    open_native_ocr_engine, set_window_capture_excluded,
};
use lumen_ir::TrackKind;
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::playback::PlaybackSession;
use crate::timeline_session::{TimelineSession, TimelineState};

#[derive(Debug, Clone, Deserialize)]
pub struct CaptureStartOptions {
    #[serde(default = "default_true")]
    pub enable_mic: bool,
    #[serde(default)]
    pub enable_system_audio: bool,
    #[serde(default)]
    pub enable_camera: bool,
    #[serde(default)]
    pub output_dir: Option<String>,
}

fn default_true() -> bool {
    true
}

impl Default for CaptureStartOptions {
    fn default() -> Self {
        Self {
            enable_mic: true,
            enable_system_audio: false,
            enable_camera: false,
            output_dir: None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct CaptureSnapshot {
    pub recording: bool,
    pub finalizing: bool,
    pub ocr_running: bool,
    pub project_dir: Option<String>,
    pub zoom_cues: usize,
    pub step_cues: usize,
    pub ocr_terms_added: usize,
    pub last_error: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct CaptureStopResult {
    pub snapshot: CaptureSnapshot,
    pub timeline_state: TimelineState,
}

struct ActiveCapture {
    session: RecordingSession,
    project_dir: PathBuf,
}

fn set_main_window_excluded(app: &tauri::AppHandle, excluded: bool) -> Result<(), String> {
    use tauri::Manager;
    let app_clone = app.clone();
    let (tx, rx) = std::sync::mpsc::sync_channel::<Result<(), String>>(1);
    app.run_on_main_thread(move || {
        let res = app_clone.get_webview_window("main").map_or(Ok(()), |win| {
            #[cfg(windows)]
            let handle = win.hwnd().map_err(|e| e.to_string())?.0 as isize;
            #[cfg(target_os = "macos")]
            let handle = win.ns_window().map_err(|e| e.to_string())? as isize;
            set_window_capture_excluded(handle, excluded).map_err(|e| e.to_string())
        });
        let _ = tx.send(res);
    })
    .map_err(|e| e.to_string())?;
    rx.recv()
        .map_err(|_| "main thread exclusion channel closed".to_string())?
}

fn clear_recording_with_error(snapshot: &Mutex<CaptureSnapshot>, msg: String) -> String {
    if let Ok(mut snap) = snapshot.lock() {
        snap.recording = false;
        snap.finalizing = false;
        snap.last_error = Some(msg.clone());
    }
    msg
}

pub struct CaptureState {
    active: Mutex<Option<ActiveCapture>>,
    snapshot: Arc<Mutex<CaptureSnapshot>>,
    ocr_gen: Arc<AtomicU64>,
}

impl Default for CaptureState {
    fn default() -> Self {
        Self {
            active: Mutex::new(None),
            snapshot: Arc::new(Mutex::new(CaptureSnapshot::default())),
            ocr_gen: Arc::new(AtomicU64::new(0)),
        }
    }
}

impl CaptureState {
    pub fn snapshot(&self) -> CaptureSnapshot {
        self.snapshot.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

pub fn default_recordings_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("LUMEN_RECORDINGS_DIR")
        && !dir.trim().is_empty()
    {
        return PathBuf::from(dir);
    }
    #[cfg(windows)]
    if let Ok(local) = std::env::var("LOCALAPPDATA")
        && !local.trim().is_empty()
    {
        return PathBuf::from(local).join("huanyu-lumen").join("recordings");
    }
    #[cfg(target_os = "macos")]
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        return PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("huanyu-lumen")
            .join("recordings");
    }
    std::env::temp_dir().join("huanyu-lumen-recordings")
}

fn new_recording_target(base_dir: &Path) -> (PathBuf, String) {
    static REC_SEQ: AtomicU64 = AtomicU64::new(0);
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let seq = REC_SEQ.fetch_add(1, Ordering::Relaxed);
    let project_id = format!("rec-{ms}-{seq}");
    let project_dir = base_dir.join(format!("{project_id}.lumenproj"));
    (project_dir, project_id)
}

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

/// Spawns post-recording idle WinRT OCR vocabulary enrichment and updates
/// the active session's `context_fingerprint` if the same project is open.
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
                enrich_package_with_ocr(&project_root, engine.as_ref(), DEFAULT_OCR_MAX_SAMPLES)
            });
            match outcome {
                Ok(report) => {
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

#[tauri::command]
pub(crate) fn capture_status(state: tauri::State<'_, AppState>) -> Result<CaptureSnapshot, String> {
    Ok(state.capture.snapshot())
}

#[tauri::command]
pub(crate) async fn capture_start(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    options: Option<CaptureStartOptions>,
) -> Result<CaptureSnapshot, String> {
    {
        let active_guard = state.capture.active.lock().map_err(|e| e.to_string())?;
        if active_guard.is_some() {
            return Err("recording already in progress".into());
        }
        let mut snap = state.capture.snapshot.lock().map_err(|e| e.to_string())?;
        if snap.recording || snap.finalizing {
            return Err("recording or finalization already in progress".into());
        }
        // Reserve the recording slot before releasing locks and spawning blocking start.
        snap.recording = true;
        snap.last_error = None;
    }

    let opts = options.unwrap_or_default();
    let configured_dir = state
        .settings
        .lock()
        .map_err(|e| e.to_string())?
        .projects_dir
        .clone();
    let base_dir = opts
        .output_dir
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            if configured_dir.trim().is_empty() {
                None
            } else {
                Some(PathBuf::from(configured_dir))
            }
        })
        .unwrap_or_else(default_recordings_dir);
    let (project_dir, project_id) = new_recording_target(&base_dir);

    if let Ok(pb) = state.playback.lock()
        && let Some(session) = pb.as_ref()
    {
        session.set_paused(true);
    }

    if let Err(e) = set_main_window_excluded(&app, true) {
        return Err(clear_recording_with_error(&state.capture.snapshot, e));
    }

    let mut cfg = SessionConfig::new(&project_dir, project_id).with_av(
        opts.enable_mic,
        opts.enable_system_audio,
        opts.enable_camera,
    );
    cfg.disabled_pids = vec![std::process::id()];
    cfg.excluded_capture_pids = vec![std::process::id()];

    let start_res = tauri::async_runtime::spawn_blocking(move || RecordingSession::start(cfg))
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r.map_err(|e| e.to_string()));

    let session = match start_res {
        Ok(s) => s,
        Err(msg) => {
            let _ = set_main_window_excluded(&app, false);
            return Err(clear_recording_with_error(&state.capture.snapshot, msg));
        }
    };

    let snapshot = CaptureSnapshot {
        recording: true,
        finalizing: false,
        ocr_running: false,
        project_dir: Some(project_dir.display().to_string()),
        zoom_cues: 0,
        step_cues: 0,
        ocr_terms_added: 0,
        last_error: None,
    };
    *state.capture.snapshot.lock().map_err(|e| e.to_string())? = snapshot.clone();
    *state.capture.active.lock().map_err(|e| e.to_string())? = Some(ActiveCapture {
        session,
        project_dir,
    });
    Ok(snapshot)
}

#[tauri::command]
pub(crate) async fn capture_stop(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<CaptureStopResult, String> {
    let active = state
        .capture
        .active
        .lock()
        .map_err(|e| e.to_string())?
        .take()
        .ok_or_else(|| "no active recording".to_string())?;
    let ActiveCapture {
        session,
        project_dir,
    } = active;

    if let Ok(mut snap) = state.capture.snapshot.lock() {
        snap.recording = false;
        snap.finalizing = true;
        snap.last_error = None;
    }

    let finalize_res = tauri::async_runtime::spawn_blocking(move || session.stop_and_finalize())
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r.map_err(|e| e.to_string()));
    let _ = set_main_window_excluded(&app, false);

    let pkg = match finalize_res {
        Ok(pkg) => pkg,
        Err(e) => return Err(clear_recording_with_error(&state.capture.snapshot, e)),
    };

    let zoom_cues = pkg
        .ir
        .track(TrackKind::Zoom)
        .map_or(0, |t| t.segments.len());
    let step_cues = pkg
        .ir
        .track(TrackKind::Step)
        .map_or(0, |t| t.segments.len());
    state.asr.cancel_transcription();
    let timeline_state = open_project_into_editor(
        &pkg.root,
        &state.timeline,
        &state.playback,
        state.playback_muted,
    )
    .map_err(|e| clear_recording_with_error(&state.capture.snapshot, e))?;

    let next_snapshot = CaptureSnapshot {
        recording: false,
        finalizing: false,
        ocr_running: true,
        project_dir: Some(project_dir.display().to_string()),
        zoom_cues,
        step_cues,
        ocr_terms_added: 0,
        last_error: None,
    };
    *state.capture.snapshot.lock().map_err(|e| e.to_string())? = next_snapshot.clone();
    spawn_idle_ocr_enrichment(
        pkg.root,
        Arc::clone(&state.timeline),
        Arc::clone(&state.capture.snapshot),
        Arc::clone(&state.capture.ocr_gen),
    );
    Ok(CaptureStopResult {
        snapshot: next_snapshot,
        timeline_state,
    })
}
