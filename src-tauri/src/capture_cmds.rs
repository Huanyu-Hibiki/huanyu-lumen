//! Tauri IPC commands for live recording (Windows M3-1 slice ⑥ / macOS M3-2 slice ④):
//! excludes the app window during recording, finalizes the `.lumenproj` on stop,
//! auto-opens it into the editor, and triggers background idle OCR enrichment.

#![cfg(any(windows, target_os = "macos"))]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use lumen_capture::{RecordingSession, SessionConfig, set_window_capture_excluded};
use lumen_ir::TrackKind;
use serde::{Deserialize, Serialize};

use crate::AppState;
pub use crate::capture_post::open_project_into_editor;
use crate::timeline_session::TimelineState;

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
    #[serde(default)]
    pub target: lumen_capture::CaptureTarget,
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
            target: lumen_capture::CaptureTarget::PrimaryDisplay,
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

    let mut cfg = SessionConfig::new(&project_dir, project_id)
        .with_av(
            opts.enable_mic,
            opts.enable_system_audio,
            opts.enable_camera,
        )
        .with_target(opts.target);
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
    crate::capture_post::spawn_idle_ocr_enrichment(
        pkg.root,
        Arc::clone(&state.timeline),
        Arc::clone(&state.capture.snapshot),
        Arc::clone(&state.capture.ocr_gen),
    );
    crate::hud_cmds::finish_recording_to_editor(&app, &project_dir.display().to_string());
    Ok(CaptureStopResult {
        snapshot: next_snapshot,
        timeline_state,
    })
}
