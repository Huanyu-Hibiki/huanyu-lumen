//! Tauri IPC commands for live recording (Windows M3-1 slice ⑥ / macOS M3-2 slice ④):
//! excludes the app window during recording, finalizes the `.lumenproj` on stop,
//! auto-opens it into the editor, and triggers background idle OCR enrichment.

#![cfg(any(windows, target_os = "macos"))]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lumen_capture::{RecordingSession, SessionConfig, set_window_capture_excluded};
use lumen_ir::TrackKind;
use serde::{Deserialize, Serialize};

use crate::AppState;
pub use crate::capture_post::open_project_into_editor;
use crate::capture_state::ActiveCapture;
pub use crate::capture_state::{CaptureSnapshot, CaptureState};
use crate::capture_state::{STOP_WAIT_LIMIT, take_when_ready};
use crate::timeline_session::TimelineState;

#[derive(Debug, Serialize)]
pub struct CaptureStopResult {
    pub snapshot: CaptureSnapshot,
    pub timeline_state: TimelineState,
}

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

fn set_main_window_excluded(app: &tauri::AppHandle, excluded: bool) -> Result<(), String> {
    use tauri::Manager;
    let app_clone = app.clone();
    crate::main_thread::run_on_main_with_timeout(
        app,
        crate::main_thread::MAIN_THREAD_TIMEOUT,
        move || {
            app_clone.get_webview_window("main").map_or(Ok(()), |win| {
                #[cfg(windows)]
                let handle = win.hwnd().map_err(|e| e.to_string())?.0 as isize;
                #[cfg(target_os = "macos")]
                let handle = win.ns_window().map_err(|e| e.to_string())? as isize;
                set_window_capture_excluded(handle, excluded).map_err(|e| e.to_string())
            })
        },
    )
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
    // Reserve the slot (recording = true) before spawning the blocking start, so a
    // stop that arrives meanwhile waits for the session instead of failing.
    state.capture.reserve_start()?;

    let opts = options.unwrap_or_default();
    let configured_dir = match state.settings.lock() {
        Ok(s) => s.projects_dir.clone(),
        Err(e) => return Err(state.capture.fail(e.to_string())),
    };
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
        return Err(state.capture.fail(e));
    }

    let enable_camera = opts.enable_camera;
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
            return Err(state.capture.fail(msg));
        }
    };

    let snapshot = CaptureSnapshot {
        recording: true,
        finalizing: false,
        ocr_running: false,
        elapsed_us: 0,
        project_dir: Some(project_dir.display().to_string()),
        zoom_cues: 0,
        step_cues: 0,
        ocr_terms_added: 0,
        last_error: None,
    };
    state.capture.install(
        ActiveCapture {
            session,
            project_dir,
        },
        snapshot.clone(),
    )?;
    use tauri::Emitter as _;
    let _ = app.emit(
        "capture_started",
        serde_json::json!({ "enable_camera": enable_camera }),
    );
    Ok(snapshot)
}

#[tauri::command]
pub(crate) async fn capture_stop(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<CaptureStopResult, String> {
    // Wait for an in-flight `capture_start` (e.g. during a TCC permission prompt)
    // instead of reporting "no active recording" and leaving a live session behind.
    let active = state.capture.active_mutex();
    let snapshot = state.capture.snapshot_mutex();
    let ActiveCapture {
        session,
        project_dir,
    } = tauri::async_runtime::spawn_blocking(move || {
        take_when_ready(
            &active,
            &snapshot,
            Duration::from_millis(50),
            STOP_WAIT_LIMIT,
        )
    })
    .await
    .map_err(|e| e.to_string())??;
    state.capture.begin_finalize()?;

    let finalize_res = tauri::async_runtime::spawn_blocking(move || session.stop_and_finalize())
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r.map_err(|e| e.to_string()));
    let _ = set_main_window_excluded(&app, false);
    use tauri::Emitter as _;
    let _ = app.emit("capture_stopped", serde_json::json!({}));

    let pkg = match finalize_res {
        Ok(pkg) => pkg,
        Err(e) => return Err(state.capture.fail(e)),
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
    .map_err(|e| state.capture.fail(e))?;

    let next_snapshot = CaptureSnapshot {
        recording: false,
        finalizing: false,
        ocr_running: true,
        elapsed_us: 0,
        project_dir: Some(project_dir.display().to_string()),
        zoom_cues,
        step_cues,
        ocr_terms_added: 0,
        last_error: None,
    };
    state.capture.set_snapshot(next_snapshot.clone())?;
    crate::capture_post::spawn_idle_ocr_enrichment(
        pkg.root,
        Arc::clone(&state.timeline),
        state.capture.snapshot_mutex(),
        state.capture.ocr_gen(),
    );
    crate::hud_cmds::finish_recording_to_editor(&app, &project_dir.display().to_string());
    Ok(CaptureStopResult {
        snapshot: next_snapshot,
        timeline_state,
    })
}
