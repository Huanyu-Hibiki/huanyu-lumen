//! huanyu-lumen desktop shell: product Tauri shell for the native preview
//! channel (Windows E5' (a1) / macOS E5'-Mac CAMetalLayer), timeline session,
//! live IR evaluation, playback controls, local Whisper ASR service, and export commands.

pub mod annotation_cmds;
pub mod asr_cloud;
pub mod asr_cmds;
pub mod asr_service;
mod asr_types;
#[cfg(any(windows, target_os = "macos"))]
pub mod capture_cmds;
#[cfg(any(windows, target_os = "macos"))]
pub mod capture_post;
mod capture_state;
pub mod commands;
pub mod diag;
pub mod export_diag;
pub mod export_project;
pub mod export_service;
#[cfg(any(windows, target_os = "macos"))]
pub mod hud_cmds;
#[cfg(any(windows, target_os = "macos"))]
mod main_thread;
pub mod playback;
mod playback_audio;
#[cfg(any(windows, target_os = "macos"))]
mod playback_camera;
pub mod playback_cmds;
pub mod preview_layout;
pub mod projects_cmds;
#[cfg(any(windows, target_os = "macos"))]
mod projects_guards;
#[cfg(any(windows, target_os = "macos"))]
pub mod region_cmds;
pub mod review_cmds;
pub mod settings;
#[cfg(any(windows, target_os = "macos"))]
pub mod teleprompter_cmds;
pub mod text_cmds;
pub mod timeline;
mod timeline_review;
pub mod timeline_session;
mod timeline_text;
mod timeline_view;

#[cfg(any(windows, target_os = "macos"))]
use std::sync::{Arc, Mutex};

pub(crate) const STAGE_ASPECT: f64 = 16.0 / 9.0;
pub(crate) const SLOT_MARGIN: f64 = 32.0;
pub(crate) const SLOT_MIN_W: f64 = 160.0;
pub(crate) const SLOT_MIN_H: f64 = 90.0;

pub(crate) const SAMPLE_DIR: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../.scratch/samples/lumen-sample.lumenproj"
);

#[cfg(any(windows, target_os = "macos"))]
#[derive(Debug, Clone, Copy, serde::Deserialize)]
pub struct SlotPayload {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) width: f64,
    pub(crate) height: f64,
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) dpr: f64,
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) struct DiagState {
    pub(crate) intervals: Mutex<Vec<(usize, f64)>>,
    #[cfg(windows)]
    pub(crate) placements: Mutex<Vec<serde_json::Value>>,
    pub(crate) size_idx: std::sync::atomic::AtomicUsize,
    pub(crate) last_present: Mutex<Option<(usize, std::time::Instant)>>,
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) static DIAG: std::sync::OnceLock<DiagState> = std::sync::OnceLock::new();

#[cfg(any(windows, target_os = "macos"))]
struct AppState {
    #[cfg(windows)]
    child_hwnd: Mutex<Option<isize>>,
    parent_window: Mutex<isize>,
    #[cfg(target_os = "macos")]
    mac_slot: Mutex<Option<lumen_render::MacPreviewSlotHandle>>,
    timeline: Arc<Mutex<Option<timeline_session::TimelineSession>>>,
    playback: Arc<Mutex<Option<playback::PlaybackSession>>>,
    asr: Arc<asr_service::AsrService>,
    capture: Arc<capture_cmds::CaptureState>,
    settings: Arc<Mutex<settings::AppSettings>>,
    playback_muted: bool,
}

#[cfg(any(windows, target_os = "macos"))]
use capture_cmds::{capture_start, capture_status, capture_stop};
#[cfg(any(windows, target_os = "macos"))]
use teleprompter_cmds::{teleprompter_close, teleprompter_status, teleprompter_toggle};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    export_diag::mark_process_start();
    #[cfg(any(windows, target_os = "macos"))]
    {
        let sample_dir = std::path::PathBuf::from(SAMPLE_DIR);
        export_diag::run_export_gate_or_continue(&sample_dir);
        let diag_auto_play = std::env::var("LUMEN_DIAG_PLAYBACK").ok().as_deref() == Some("1")
            || std::env::var("LUMEN_DIAG").ok().as_deref() == Some("1")
            || std::env::var("LUMEN_DIAG_COLDSTART").ok().as_deref() == Some("1");
        let diag_mode =
            diag_auto_play || std::env::var("LUMEN_EXPORT_GATE").ok().as_deref() == Some("1");
        // Normal launches open the Project Library Home with no preloaded sample.
        let timeline_opened = if diag_mode {
            let res = timeline_session::TimelineSession::open_package(&sample_dir);
            if let Err(e) = &res {
                eprintln!("[lumen] timeline session unavailable: {e}");
            }
            res.ok()
        } else {
            None
        };
        let timeline = Arc::new(Mutex::new(timeline_opened));
        let playback = Arc::new(Mutex::new(None::<playback::PlaybackSession>));
        let asr = Arc::new(asr_service::AsrService::default_runtime());
        let capture = Arc::new(capture_cmds::CaptureState::default());
        let app_settings = Arc::new(Mutex::new(settings::load_settings()));
        let playback_muted = diag_auto_play;
        let app_state = AppState {
            #[cfg(windows)]
            child_hwnd: Mutex::new(None),
            parent_window: Mutex::new(0),
            #[cfg(target_os = "macos")]
            mac_slot: Mutex::new(None),
            timeline: Arc::clone(&timeline),
            playback: Arc::clone(&playback),
            asr,
            capture,
            settings: app_settings,
            playback_muted,
        };
        tauri::Builder::default()
            .manage(app_state)
            .invoke_handler(tauri::generate_handler![
                playback_cmds::sync_preview_slot,
                playback_cmds::hide_preview_slot,
                playback_cmds::show_preview_slot,
                playback_cmds::preview_slot_size,
                playback_cmds::report_ready,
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
                commands::timeline_set_canvas_layout,
                commands::export_current_project,
                commands::export_current_srt,
                commands::timeline_undo,
                commands::timeline_redo,
                playback_cmds::playback_position_us,
                playback_cmds::playback_status,
                playback_cmds::playback_seek,
                playback_cmds::playback_step_frame,
                playback_cmds::playback_toggle_pause,
                settings::settings_get,
                settings::settings_save,
                projects_cmds::projects_list,
                projects_cmds::project_open,
                projects_cmds::project_open_sample,
                projects_cmds::project_close,
                projects_cmds::project_rename,
                projects_cmds::project_delete,
                projects_cmds::project_reveal,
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
                annotation_cmds::timeline_add_annotation,
                annotation_cmds::timeline_active_annotations,
                annotation_cmds::timeline_update_annotation,
                text_cmds::timeline_set_camera_cutout,
                review_cmds::timeline_pending_proposal,
                review_cmds::timeline_accept_proposal,
                review_cmds::timeline_reject_proposal,
                capture_status,
                capture_start,
                capture_stop,
                hud_cmds::hud_open,
                hud_cmds::hud_close,
                hud_cmds::hud_set_expanded,
                hud_cmds::hud_set_webcam,
                hud_cmds::capture_list_sources,
                region_cmds::region_selector_open,
                region_cmds::region_selector_confirm,
                region_cmds::region_selector_cancel,
                teleprompter_status,
                teleprompter_toggle,
                teleprompter_close
            ])
            .setup(move |app| {
                use tauri::Manager;
                let window = app.get_webview_window("main").expect("main window");
                #[cfg(windows)]
                let host = {
                    let main_raw = window.hwnd().map_err(|e| e.to_string())?.0 as isize;
                    *app.state::<AppState>()
                        .parent_window
                        .lock()
                        .expect("parent window lock") = main_raw;
                    let host = lumen_render::WinPreviewSurfaceHost::new(main_raw)
                        .map_err(|e| e.to_string())?;
                    let child_raw = host.child_hwnd();
                    if !diag_mode {
                        lumen_render::set_child_slot_visible(child_raw, false);
                    }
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
                    host
                };
                #[cfg(target_os = "macos")]
                let host = {
                    let ns_win = window.ns_window().map_err(|e| e.to_string())? as usize;
                    *app.state::<AppState>()
                        .parent_window
                        .lock()
                        .expect("parent window lock") = ns_win as isize;
                    // Safety: `window` owns the live `NSWindow` and we call
                    // `slot.invalidate()` on `WindowEvent::Destroyed` before teardown.
                    let host = unsafe { lumen_render::MacMetalSurfaceHost::new(ns_win) }
                        .map_err(|e| e.to_string())?;
                    let slot = host.slot_handle();
                    if !diag_mode {
                        let _ = unsafe { lumen_render::set_mac_slot_hidden_on_main(&slot, true) };
                    }
                    *app.state::<AppState>()
                        .mac_slot
                        .lock()
                        .expect("mac slot lock") = Some(slot);
                    host
                };
                diag::init_playback_diag();
                let handle = app.handle().clone();
                let start_paused = !diag_auto_play;
                std::thread::spawn(move || {
                    playback::render_loop(
                        host,
                        handle,
                        playback_muted,
                        start_paused,
                        playback,
                        timeline,
                    )
                });
                Ok(())
            })
            .on_window_event(|window, event| {
                use tauri::{Emitter as _, Manager as _};
                let label = window.label();
                if matches!(event, tauri::WindowEvent::Destroyed) {
                    if label == hud_cmds::WEBCAM_LABEL {
                        let _ = window
                            .app_handle()
                            .emit("webcam_closed", serde_json::json!({}));
                    } else if label == teleprompter_cmds::TELEPROMPTER_LABEL {
                        let _ = window
                            .app_handle()
                            .emit("teleprompter_closed", serde_json::json!({}));
                    } else if label == "main" {
                        let state = window.state::<AppState>();
                        if let Ok(mut p) = state.parent_window.lock() {
                            *p = 0;
                        }
                        #[cfg(target_os = "macos")]
                        if let Ok(mut slot) = state.mac_slot.lock()
                            && let Some(h) = slot.take()
                        {
                            h.invalidate();
                        }
                    }
                }
                #[cfg(target_os = "macos")]
                if label == "main" && matches!(event, tauri::WindowEvent::ScaleFactorChanged { .. })
                {
                    let state = window.state::<AppState>();
                    if let Ok(slot_guard) = state.mac_slot.lock()
                        && let Some(h) = slot_guard.clone()
                    {
                        let _ = window.app_handle().run_on_main_thread(move || {
                            // Safety: `main` is still alive and `invalidate()` runs on destroy.
                            let _ = unsafe { lumen_render::reapply_mac_slot_on_main(&h) };
                        });
                    }
                }
            })
            .run(tauri::generate_context!())
            .expect("error while running huanyu-lumen");
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        tauri::Builder::default()
            .invoke_handler(tauri::generate_handler![
                playback_cmds::preview_slot_size,
                playback_cmds::report_ready
            ])
            .run(tauri::generate_context!())
            .expect("error while running huanyu-lumen");
    }
}
