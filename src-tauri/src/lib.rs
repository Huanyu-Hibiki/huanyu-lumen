//! huanyu-lumen desktop shell (slices 4–5 + M1-2/M1-3 wiring): product
//! Tauri shell for the native preview channel (E5' locked (a1): child HWND
//! under the transparent WebView2). The React frontend only measures and
//! reports; stage geometry lives in [`preview_layout`], timeline math in
//! [`timeline`], playback wiring in [`playback`], diagnostics in [`diag`].

pub mod diag;
pub mod playback;
pub mod preview_layout;
pub mod timeline;

/// Stage constants owned by the shell; the frontend never re-derives them.
const STAGE_ASPECT: f64 = 16.0 / 9.0;
const SLOT_MARGIN: f64 = 32.0;
const SLOT_MIN_W: f64 = 160.0;
const SLOT_MIN_H: f64 = 90.0;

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

/// Prototype route selector for the webview bootstrap (`M1-3 slice 2 A/B`).
#[tauri::command]
fn proto_mode() -> Result<String, String> {
    let mode = if std::env::var("LUMEN_PROTO_AB").ok().as_deref() == Some("1") {
        "ab"
    } else {
        ""
    };
    Ok(mode.into())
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

/// AppState handed to Tauri commands.
#[cfg(windows)]
struct AppState {
    child_hwnd: std::sync::Mutex<Option<isize>>,
    parent_hwnd: std::sync::Mutex<isize>,
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(windows)]
    {
        let app_state = AppState {
            child_hwnd: std::sync::Mutex::new(None),
            parent_hwnd: std::sync::Mutex::new(0),
        };
        tauri::Builder::default()
            .manage(app_state)
            .invoke_handler(tauri::generate_handler![
                sync_preview_slot,
                preview_slot_size,
                report_ready,
                report_proto_ab,
                proto_mode
            ])
            .setup(|app| {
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
                std::thread::spawn(move || playback::render_loop(host, handle, muted));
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
