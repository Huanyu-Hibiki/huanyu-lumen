//! huanyu-lumen desktop shell (M1-2/M1-3 wiring): product Tauri shell for
//! the native preview channel (E5' locked (a1)) + timeline editing session.
//! The React frontend only measures and reports; stage geometry lives in
//! [`preview_layout`], timeline math in [`timeline`], playback wiring in
//! [`playback`], the edit session in [`timeline_session`], diagnostics in
//! [`diag`].

pub mod diag;
pub mod export_diag;
pub mod export_service;
pub mod playback;
pub mod preview_layout;
pub mod timeline;
pub mod timeline_session;

use std::sync::{Arc, Mutex};

/// Stage constants owned by the shell; the frontend never re-derives them.
const STAGE_ASPECT: f64 = 16.0 / 9.0;
const SLOT_MARGIN: f64 = 32.0;
const SLOT_MIN_W: f64 = 160.0;
const SLOT_MIN_H: f64 = 90.0;

/// Sample package used by playback + the timeline session (slice-scoped
/// constant; M1-3 replaces it with a real open-project flow).
const SAMPLE_DIR: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../.scratch/samples/lumen-sample.lumenproj"
);

/// Slot rect as measured by the React overlay, in CSS pixels plus the device
/// pixel ratio it was measured at.
#[cfg(windows)]
#[derive(Debug, Clone, Copy, serde::Deserialize)]
pub struct SlotPayload {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    dpr: f64,
}

/// Diagnostics sampler shared by the render loop (playback.rs), the slot
/// command and the protocol thread. `size_idx` labels intervals with the
/// current sweep block.
#[cfg(windows)]
pub(crate) struct DiagState {
    pub(crate) intervals: std::sync::Mutex<Vec<(usize, f64)>>,
    pub(crate) placements: std::sync::Mutex<Vec<serde_json::Value>>,
    pub(crate) size_idx: std::sync::atomic::AtomicUsize,
    pub(crate) last_present: std::sync::Mutex<Option<(usize, std::time::Instant)>>,
}

#[cfg(windows)]
pub(crate) static DIAG: std::sync::OnceLock<DiagState> = std::sync::OnceLock::new();

/// Mirrors the frontend-measured slot onto the native child HWND (CSS × dpr,
/// rounded per edge). Slots below 16 CSS px are ignored (page still laying
/// out) exactly like the spike did.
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
            record_placement(d, parent, hwnd, &slot);
        }
    }
    Ok(())
}

/// Under diagnostics: compare the just-placed child rect against the
/// expected CSS→physical mapping, relative to the parent client origin.
#[cfg(windows)]
fn record_placement(d: &DiagState, parent_hwnd: isize, child_hwnd: isize, slot: &SlotPayload) {
    use windows::Win32::Foundation::{POINT, RECT};
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
    unsafe {
        let expected = [
            (slot.x * slot.dpr).round() as i32,
            (slot.y * slot.dpr).round() as i32,
            (slot.width * slot.dpr).round() as i32,
            (slot.height * slot.dpr).round() as i32,
        ];
        let mut origin = POINT { x: 0, y: 0 };
        let _ = ClientToScreen(HWND(parent_hwnd as *mut _), &mut origin);
        let mut rc = RECT::default();
        let _ = GetWindowRect(HWND(child_hwnd as *mut _), &mut rc);
        let actual = [
            rc.left - origin.x,
            rc.top - origin.y,
            rc.right - rc.left,
            rc.bottom - rc.top,
        ];
        let delta = diag::align_delta(expected, actual);
        let entry = serde_json::json!({
            "size_idx": d.size_idx.load(std::sync::atomic::Ordering::Relaxed),
            "expected_px": expected,
            "actual_px": actual,
            "delta": { "dx": delta.dx, "dy": delta.dy, "dw": delta.dw, "dh": delta.dh },
            "pass_within_1px": diag::within_1px(&delta),
        });
        d.placements.lock().expect("placements lock").push(entry);
    }
}

#[cfg(windows)]
use windows::Win32::Foundation::HWND;

/// Stage-fit answer for the frontend: the single sizing truth
/// ([`preview_layout::fit_stage`]), golden-tested in this crate.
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
fn report_ready() -> Result<(), String> {
    Ok(())
}

/// Timeline state snapshot for the frontend.
#[tauri::command]
fn timeline_state(state: tauri::State<'_, AppState>) -> Result<serde_json::Value, String> {
    let guard = state.timeline.lock().map_err(|e| e.to_string())?;
    guard
        .as_ref()
        .ok_or_else(|| "timeline session unavailable".to_string())
        .map(|session| serde_json::to_value(session.state()).expect("state serializes"))
}

/// Applies one timeline edit command and returns the fresh state.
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

/// Drag-drop handler: px→magnet→index derivation in Rust (single truth).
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

/// Subtitle cue text edit (CAS via expected_text).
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

/// Playback head position in µs (timeline playhead); -1 when not playing.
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

/// M1-3 prototype A/B results (throwaway page `?proto=ab`): persist to
/// `.scratch/diag/proto-ab.json` and self-exit when launched unattended.
#[tauri::command]
fn report_proto_ab(report: serde_json::Value, handle: tauri::AppHandle) -> Result<(), String> {
    let out_dir = std::path::Path::new(".scratch/diag");
    let _ = std::fs::create_dir_all(out_dir);
    let path = out_dir.join("proto-ab.json");
    let written = std::fs::write(
        &path,
        serde_json::to_string_pretty(&report).unwrap_or_default(),
    );
    eprintln!(
        "[lumen-diag] proto-ab report={:?} ({written:?})",
        path.display()
    );
    if std::env::var("LUMEN_PROTO_AB").ok().as_deref() == Some("1") {
        handle.exit(0);
    }
    Ok(())
}

/// Prototype route selector for the webview bootstrap (`M1-3 slice 2 A/B`).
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

/// Drag-latency bench results (M1-3 exit gate): persist to
/// `.scratch/diag/drag-report.json` and self-exit when launched unattended.
#[tauri::command]
fn report_drag_latency(report: serde_json::Value, handle: tauri::AppHandle) -> Result<(), String> {
    let out_dir = std::path::Path::new(".scratch/diag");
    let _ = std::fs::create_dir_all(out_dir);
    let path = out_dir.join("drag-report.json");
    let written = std::fs::write(
        &path,
        serde_json::to_string_pretty(&report).unwrap_or_default(),
    );
    eprintln!(
        "[lumen-diag] drag report={:?} ({written:?})",
        path.display()
    );
    if std::env::var("LUMEN_DIAG_DRAG").ok().as_deref() == Some("1") {
        handle.exit(0);
    }
    Ok(())
}

/// AppState handed to Tauri commands.
#[cfg(windows)]
struct AppState {
    child_hwnd: std::sync::Mutex<Option<isize>>,
    parent_hwnd: std::sync::Mutex<isize>,
    timeline: Mutex<Option<timeline_session::TimelineSession>>,
    playback: Arc<Mutex<Option<playback::PlaybackSession>>>,
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(windows)]
    {
        let sample_dir = std::path::PathBuf::from(SAMPLE_DIR);
        export_diag::run_export_gate_or_continue(&sample_dir);
        // Timeline session: opened from the sample package; a failure keeps
        // the shell alive with the editing commands reporting unavailable.
        let timeline = timeline_session::TimelineSession::open_package(&sample_dir);
        if let Err(e) = &timeline {
            eprintln!("[lumen] timeline session unavailable: {e}");
        }
        let playback = Arc::new(Mutex::new(None::<playback::PlaybackSession>));
        let app_state = AppState {
            child_hwnd: std::sync::Mutex::new(None),
            parent_hwnd: std::sync::Mutex::new(0),
            timeline: Mutex::new(timeline.ok()),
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
                        intervals: std::sync::Mutex::new(Vec::new()),
                        placements: std::sync::Mutex::new(Vec::new()),
                        size_idx: std::sync::atomic::AtomicUsize::new(usize::MAX),
                        last_present: std::sync::Mutex::new(None),
                    });
                    let handle = app.handle().clone();
                    std::thread::spawn(move || diag::run_protocol(handle, main_raw, child_raw));
                }
                diag::init_playback_diag();
                let muted = std::env::var("LUMEN_DIAG_PLAYBACK").ok().as_deref() == Some("1")
                    || std::env::var("LUMEN_DIAG").ok().as_deref() == Some("1");
                let handle = app.handle().clone();
                std::thread::spawn(move || playback::render_loop(host, handle, muted, playback));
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
