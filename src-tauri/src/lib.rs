//! huanyu-lumen desktop shell: product Tauri shell for the native preview
//! channel (E5' locked (a1)), timeline session, live IR evaluation, playback
//! controls, local Whisper ASR service, and export commands.

pub mod asr_cmds;
pub mod asr_service;
#[cfg(windows)]
pub mod capture_cmds;
pub mod commands;
pub mod diag;
pub mod export_diag;
pub mod export_project;
pub mod export_service;
pub mod playback;
#[cfg(windows)]
mod playback_camera;
pub mod preview_layout;
pub mod review_cmds;
#[cfg(windows)]
pub mod teleprompter_cmds;
pub mod text_cmds;
pub mod timeline;
mod timeline_review;
pub mod timeline_session;
mod timeline_text;
mod timeline_view;

use std::sync::{Arc, Mutex};

pub(crate) const STAGE_ASPECT: f64 = 16.0 / 9.0;
pub(crate) const SLOT_MARGIN: f64 = 32.0;
pub(crate) const SLOT_MIN_W: f64 = 160.0;
pub(crate) const SLOT_MIN_H: f64 = 90.0;

pub(crate) const SAMPLE_DIR: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../.scratch/samples/lumen-sample.lumenproj"
);

#[cfg(windows)]
#[derive(Debug, Clone, Copy, serde::Deserialize)]
pub struct SlotPayload {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) width: f64,
    pub(crate) height: f64,
    pub(crate) dpr: f64,
}

#[cfg(windows)]
pub(crate) struct DiagState {
    pub(crate) intervals: Mutex<Vec<(usize, f64)>>,
    pub(crate) placements: Mutex<Vec<serde_json::Value>>,
    pub(crate) size_idx: std::sync::atomic::AtomicUsize,
    pub(crate) last_present: Mutex<Option<(usize, std::time::Instant)>>,
}

#[cfg(windows)]
pub(crate) static DIAG: std::sync::OnceLock<DiagState> = std::sync::OnceLock::new();

#[cfg(windows)]
struct AppState {
    child_hwnd: Mutex<Option<isize>>,
    parent_hwnd: Mutex<isize>,
    timeline: Arc<Mutex<Option<timeline_session::TimelineSession>>>,
    playback: Arc<Mutex<Option<playback::PlaybackSession>>>,
    asr: Arc<asr_service::AsrService>,
    capture: Arc<capture_cmds::CaptureState>,
    playback_muted: bool,
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    export_diag::mark_process_start();
    #[cfg(windows)]
    {
        let sample_dir = std::path::PathBuf::from(SAMPLE_DIR);
        export_diag::run_export_gate_or_continue(&sample_dir);
        let timeline_opened = timeline_session::TimelineSession::open_package(&sample_dir);
        if let Err(e) = &timeline_opened {
            eprintln!("[lumen] timeline session unavailable: {e}");
        }
        let timeline = Arc::new(Mutex::new(timeline_opened.ok()));
        let playback = Arc::new(Mutex::new(None::<playback::PlaybackSession>));
        let asr = Arc::new(asr_service::AsrService::default_runtime());
        let capture = Arc::new(capture_cmds::CaptureState::default());
        let playback_muted = std::env::var("LUMEN_DIAG_PLAYBACK").ok().as_deref() == Some("1")
            || std::env::var("LUMEN_DIAG").ok().as_deref() == Some("1")
            || std::env::var("LUMEN_DIAG_COLDSTART").ok().as_deref() == Some("1");
        let app_state = AppState {
            child_hwnd: Mutex::new(None),
            parent_hwnd: Mutex::new(0),
            timeline: Arc::clone(&timeline),
            playback: Arc::clone(&playback),
            asr,
            capture,
            playback_muted,
        };
        tauri::Builder::default()
            .manage(app_state)
            .invoke_handler(tauri::generate_handler![
                commands::sync_preview_slot,
                commands::preview_slot_size,
                commands::report_ready,
                commands::timeline_state,
                commands::timeline_split,
                commands::timeline_delete,
                commands::timeline_move_at_px,
                commands::timeline_set_speed,
                commands::timeline_set_subtitle_text,
                commands::timeline_set_subtitle_range,
                commands::timeline_split_subtitle,
                commands::timeline_merge_subtitles,
                commands::timeline_resolve_subtitle_correction,
                commands::timeline_add_manual_zoom,
                commands::timeline_set_camera_layout,
                commands::export_current_project,
                commands::export_current_srt,
                commands::timeline_undo,
                commands::timeline_redo,
                commands::playback_position_us,
                commands::playback_seek,
                commands::playback_toggle_pause,
                asr_cmds::asr_overview,
                asr_cmds::asr_import_model,
                asr_cmds::asr_download_model,
                asr_cmds::asr_cancel_download,
                asr_cmds::asr_remove_model,
                asr_cmds::asr_start_transcribe,
                asr_cmds::asr_cancel_transcribe,
                asr_cmds::asr_poll_status,
                asr_cmds::asr_calibrate_subtitles,
                text_cmds::timeline_set_step_title,
                text_cmds::timeline_add_step_at_playhead,
                text_cmds::timeline_set_step_range,
                text_cmds::timeline_ripple_delete_range,
                text_cmds::timeline_delete_transcript_words,
                text_cmds::timeline_add_annotation,
                text_cmds::timeline_set_camera_cutout,
                review_cmds::timeline_pending_proposal,
                review_cmds::timeline_accept_proposal,
                review_cmds::timeline_reject_proposal,
                capture_cmds::capture_status,
                capture_cmds::capture_start,
                capture_cmds::capture_stop,
                teleprompter_cmds::teleprompter_status,
                teleprompter_cmds::teleprompter_toggle,
                teleprompter_cmds::teleprompter_close
            ])
            .setup(move |app| {
                use tauri::Manager;
                let window = app.get_webview_window("main").expect("main window");
                let main_raw = window.hwnd().map_err(|e| e.to_string())?.0 as isize;
                *app.state::<AppState>()
                    .parent_hwnd
                    .lock()
                    .expect("parent hwnd lock") = main_raw;
                let host = lumen_render::WinPreviewSurfaceHost::new(main_raw)
                    .map_err(|e| e.to_string())?;
                let child_raw = host.child_hwnd();
                *app.state::<AppState>()
                    .child_hwnd
                    .lock()
                    .expect("child hwnd lock") = Some(child_raw);
                if std::env::var("LUMEN_DIAG").ok().as_deref() == Some("1") {
                    let _ = DIAG.set(DiagState {
                        intervals: Mutex::new(Vec::new()),
                        placements: Mutex::new(Vec::new()),
                        size_idx: std::sync::atomic::AtomicUsize::new(usize::MAX),
                        last_present: Mutex::new(None),
                    });
                    let handle = app.handle().clone();
                    std::thread::spawn(move || diag::run_protocol(handle, main_raw, child_raw));
                }
                diag::init_playback_diag();
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    playback::render_loop(host, handle, playback_muted, playback, timeline)
                });
                Ok(())
            })
            .run(tauri::generate_context!())
            .expect("error while running huanyu-lumen");
    }
    #[cfg(not(windows))]
    {
        tauri::Builder::default()
            .invoke_handler(tauri::generate_handler![
                commands::preview_slot_size,
                commands::report_ready
            ])
            .run(tauri::generate_context!())
            .expect("error while running huanyu-lumen");
    }
}
