//! huanyu-lumen desktop shell (M1-2/M1-3/M1-4 wiring): product Tauri shell
//! for the native preview channel (E5' locked (a1)), timeline session, live
//! IR evaluation, and export commands.

pub mod diag;
pub mod export_diag;
pub mod export_project;
pub mod export_service;
pub mod playback;
pub mod preview_layout;
pub mod timeline;
pub mod timeline_session;

use std::sync::{Arc, Mutex};

const STAGE_ASPECT: f64 = 16.0 / 9.0;
const SLOT_MARGIN: f64 = 32.0;
const SLOT_MIN_W: f64 = 160.0;
const SLOT_MIN_H: f64 = 90.0;

const SAMPLE_DIR: &str = concat!(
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
#[tauri::command]
fn sync_preview_slot(state: tauri::State<'_, AppState>, slot: SlotPayload) -> Result<(), String> {
    if slot.width < 16.0 || slot.height < 16.0 {
        return Ok(());
    }
    let guard = state.child_hwnd.lock().map_err(|e| e.to_string())?;
    if let Some(hwnd) = *guard {
        lumen_render::place_child_slot(hwnd, slot.x, slot.y, slot.width, slot.height, slot.dpr)
            .map_err(|e| e.to_string())?;
        let parent = *state.parent_hwnd.lock().map_err(|e| e.to_string())?;
        if let Some(d) = DIAG.get() {
            diag::record_placement(d, parent, hwnd, &slot);
        }
    }
    Ok(())
}

#[tauri::command]
fn preview_slot_size(stage_width: f64, stage_height: f64) -> (f64, f64) {
    preview_layout::fit_stage(
        stage_width,
        stage_height,
        STAGE_ASPECT,
        SLOT_MARGIN,
        SLOT_MIN_W,
        SLOT_MIN_H,
    )
}

#[tauri::command]
fn report_ready(handle: tauri::AppHandle) -> Result<(), String> {
    export_diag::on_frontend_ready(&handle, std::path::Path::new(SAMPLE_DIR));
    Ok(())
}

#[tauri::command]
fn timeline_state(state: tauri::State<'_, AppState>) -> Result<serde_json::Value, String> {
    let guard = state.timeline.lock().map_err(|e| e.to_string())?;
    guard
        .as_ref()
        .ok_or_else(|| "timeline session unavailable".to_string())
        .map(|session| serde_json::to_value(session.state()).expect("state serializes"))
}

fn timeline_edit(
    state: &AppState,
    apply: impl FnOnce(
        &mut timeline_session::TimelineSession,
    ) -> Result<
        timeline_session::TimelineState,
        timeline_session::TimelineSessionError,
    >,
) -> Result<serde_json::Value, String> {
    let mut guard = state.timeline.lock().map_err(|e| e.to_string())?;
    let session = guard
        .as_mut()
        .ok_or_else(|| "timeline session unavailable".to_string())?;
    let new_state = apply(session).map_err(|e| e.to_string())?;
    serde_json::to_value(new_state).map_err(|e| e.to_string())
}

#[tauri::command]
fn timeline_split(
    state: tauri::State<'_, AppState>,
    t_us: i64,
) -> Result<serde_json::Value, String> {
    timeline_edit(&state, |session| session.split(t_us))
}

#[tauri::command]
fn timeline_delete(
    state: tauri::State<'_, AppState>,
    segment_id: String,
) -> Result<serde_json::Value, String> {
    timeline_edit(&state, |session| session.delete(&segment_id))
}

#[tauri::command]
fn timeline_set_speed(
    state: tauri::State<'_, AppState>,
    segment_id: String,
    speed: f64,
) -> Result<serde_json::Value, String> {
    timeline_edit(&state, |session| session.set_speed(&segment_id, speed))
}

#[tauri::command]
fn timeline_move_at_px(
    state: tauri::State<'_, AppState>,
    segment_id: String,
    drop_px: f64,
    px_per_second: f64,
    scroll_us: i64,
) -> Result<serde_json::Value, String> {
    timeline_edit(&state, |session| {
        session.move_at_px(&segment_id, drop_px, px_per_second, scroll_us)
    })
}

#[tauri::command]
fn timeline_set_subtitle_text(
    state: tauri::State<'_, AppState>,
    cue_id: String,
    expected_text: Option<String>,
    new_text: String,
) -> Result<serde_json::Value, String> {
    timeline_edit(&state, |session| {
        session.set_subtitle_text(&cue_id, expected_text.as_deref(), &new_text)
    })
}

#[tauri::command]
fn timeline_add_manual_zoom(
    state: tauri::State<'_, AppState>,
    rect: [f32; 4],
) -> Result<serde_json::Value, String> {
    let playhead = state
        .playback
        .lock()
        .map_err(|e| e.to_string())?
        .as_ref()
        .map_or(-1_i64, |s| s.position_us());
    timeline_edit(&state, |session| {
        let dur = lumen_ir::timeline_duration(session.session_ir()).0.max(1);
        let center = if playhead >= 0 { playhead } else { 3_000_000 };
        let start = (center - 1_000_000).clamp(0, (dur - 2_000_000).max(0));
        let end = (start + 2_000_000).min(dur);
        session.add_manual_zoom(start, end, rect)
    })
}

#[tauri::command]
fn timeline_set_camera_layout(
    state: tauri::State<'_, AppState>,
    layout: String,
) -> Result<serde_json::Value, String> {
    timeline_edit(&state, |session| session.set_camera_layout(&layout))
}

#[tauri::command]
async fn export_current_project(
    state: tauri::State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    let ir = state
        .timeline
        .lock()
        .map_err(|e| e.to_string())?
        .as_ref()
        .ok_or_else(|| "timeline session unavailable".to_string())?
        .ir_snapshot();
    let sample_dir = std::path::PathBuf::from(SAMPLE_DIR);
    let out_dir = export_diag::diag_out_dir(&sample_dir);
    let _ = std::fs::create_dir_all(&out_dir);
    let out = out_dir.join("lumen-ui-export.mp4");
    tauri::async_runtime::spawn_blocking(move || {
        let t0 = std::time::Instant::now();
        let r = export_project::export_project(&sample_dir, &ir, &out, 24_000_000)
            .map_err(|e| e.to_string())?;
        Ok(serde_json::json!({
            "out_path": r.path.display().to_string(),
            "frames": r.frames,
            "wall_secs": t0.elapsed().as_secs_f64(),
            "ssim_frame0": r.ssim_frame0,
        }))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn export_current_srt(state: tauri::State<'_, AppState>) -> Result<serde_json::Value, String> {
    let ir = state
        .timeline
        .lock()
        .map_err(|e| e.to_string())?
        .as_ref()
        .ok_or_else(|| "timeline session unavailable".to_string())?
        .ir_snapshot();
    let srt = lumen_ir::export_srt(&ir);
    let out_dir = export_diag::diag_out_dir(std::path::Path::new(SAMPLE_DIR));
    let _ = std::fs::create_dir_all(&out_dir);
    let out = out_dir.join("lumen-ui-export.srt");
    std::fs::write(&out, &srt).map_err(|e| e.to_string())?;
    Ok(serde_json::json!({
        "out_path": out.display().to_string(),
        "bytes": srt.len(),
    }))
}

#[tauri::command]
fn playback_position_us(state: tauri::State<'_, AppState>) -> Result<i64, String> {
    Ok(state
        .playback
        .lock()
        .map_err(|e| e.to_string())?
        .as_ref()
        .map_or(-1, |session| session.position_us()))
}

#[tauri::command]
fn timeline_undo(state: tauri::State<'_, AppState>) -> Result<serde_json::Value, String> {
    timeline_edit(&state, |session| session.undo())
}

#[tauri::command]
fn timeline_redo(state: tauri::State<'_, AppState>) -> Result<serde_json::Value, String> {
    timeline_edit(&state, |session| session.redo())
}

fn write_diag_and_maybe_exit(
    filename: &str,
    env_flag: &str,
    report: serde_json::Value,
    handle: tauri::AppHandle,
) {
    let out_dir = std::path::Path::new(".scratch/diag");
    let _ = std::fs::create_dir_all(out_dir);
    let path = out_dir.join(filename);
    let written = std::fs::write(
        &path,
        serde_json::to_string_pretty(&report).unwrap_or_default(),
    );
    eprintln!("[lumen-diag] {filename}={:?} ({written:?})", path.display());
    if std::env::var(env_flag).ok().as_deref() == Some("1") {
        handle.exit(0);
    }
}

#[tauri::command]
fn report_proto_ab(report: serde_json::Value, handle: tauri::AppHandle) -> Result<(), String> {
    write_diag_and_maybe_exit("proto-ab.json", "LUMEN_PROTO_AB", report, handle);
    Ok(())
}

#[tauri::command]
fn proto_mode() -> Result<String, String> {
    if std::env::var("LUMEN_PROTO_AB").ok().as_deref() == Some("1") {
        return Ok("ab".into());
    }
    if std::env::var("LUMEN_DIAG_DRAG").ok().as_deref() == Some("1") {
        return Ok("drag".into());
    }
    Ok("".into())
}

#[tauri::command]
fn report_drag_latency(report: serde_json::Value, handle: tauri::AppHandle) -> Result<(), String> {
    write_diag_and_maybe_exit("drag-report.json", "LUMEN_DIAG_DRAG", report, handle);
    Ok(())
}

#[cfg(windows)]
struct AppState {
    child_hwnd: Mutex<Option<isize>>,
    parent_hwnd: Mutex<isize>,
    timeline: Arc<Mutex<Option<timeline_session::TimelineSession>>>,
    playback: Arc<Mutex<Option<playback::PlaybackSession>>>,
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
        let app_state = AppState {
            child_hwnd: Mutex::new(None),
            parent_hwnd: Mutex::new(0),
            timeline: Arc::clone(&timeline),
            playback: Arc::clone(&playback),
        };
        tauri::Builder::default()
            .manage(app_state)
            .invoke_handler(tauri::generate_handler![
                sync_preview_slot,
                preview_slot_size,
                report_ready,
                report_proto_ab,
                report_drag_latency,
                proto_mode,
                timeline_state,
                timeline_split,
                timeline_delete,
                timeline_move_at_px,
                timeline_set_speed,
                timeline_set_subtitle_text,
                timeline_add_manual_zoom,
                timeline_set_camera_layout,
                export_current_project,
                export_current_srt,
                timeline_undo,
                timeline_redo,
                playback_position_us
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
                let muted = std::env::var("LUMEN_DIAG_PLAYBACK").ok().as_deref() == Some("1")
                    || std::env::var("LUMEN_DIAG").ok().as_deref() == Some("1")
                    || std::env::var("LUMEN_DIAG_COLDSTART").ok().as_deref() == Some("1");
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    playback::render_loop(host, handle, muted, playback, timeline)
                });
                Ok(())
            })
            .run(tauri::generate_context!())
            .expect("error while running huanyu-lumen");
    }
    #[cfg(not(windows))]
    {
        tauri::Builder::default()
            .invoke_handler(tauri::generate_handler![preview_slot_size, report_ready])
            .run(tauri::generate_context!())
            .expect("error while running huanyu-lumen");
    }
}
