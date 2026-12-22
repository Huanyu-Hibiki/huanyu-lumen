//! huanyu-lumen desktop shell (slices ④–⑤): product Tauri shell wiring the
//! native preview channel (E5' locked (a1): child HWND under the transparent
//! WebView2, V1 = window as Tauri builds it). The React frontend only
//! measures and reports; every stage-geometry decision lives in
//! [`preview_layout`] (golden-tested single source of truth). Slice ⑤ adds
//! the unattended diagnostics protocol (`LUMEN_DIAG=1`) for the M1-1 exit
//! gates: fps ≥ 55 and slot alignment ≤ 1 px on the real window.

pub mod diag;
pub mod preview_layout;

use lumen_ir::{Background, BackgroundKind, Canvas};

/// Stage constants owned by the shell; the frontend never re-derives them.
const STAGE_ASPECT: f64 = 16.0 / 9.0;
const SLOT_MARGIN: f64 = 32.0;
const SLOT_MIN_W: f64 = 160.0;
const SLOT_MIN_H: f64 = 90.0;

/// Placeholder stage until the M1-2 decoder feeds real NV12 frames: the
/// standard sample-pack canvas literal (same gradient the golden tests pin).
fn placeholder_canvas() -> Canvas {
    Canvas {
        width: 1920,
        height: 1080,
        fps: 60,
        aspect: "16:9".into(),
        background: Background {
            kind: BackgroundKind::Gradient,
            angle_deg: 135,
            stops: vec!["#131b2e".into(), "#090d17".into()],
        },
        padding_ratio: 0.06,
        corner_radius_px: 16.0,
        shadow_intensity: 0.35,
    }
}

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

/// Diagnostics sampler shared by the render loop, the slot command and the
/// protocol thread. `size_idx` labels intervals with the current sweep block.
#[cfg(windows)]
struct DiagState {
    intervals: std::sync::Mutex<Vec<(usize, f64)>>,
    placements: std::sync::Mutex<Vec<serde_json::Value>>,
    size_idx: std::sync::atomic::AtomicUsize,
    last_present: std::sync::Mutex<Option<(usize, std::time::Instant)>>,
}

#[cfg(windows)]
static DIAG: std::sync::OnceLock<DiagState> = std::sync::OnceLock::new();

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

// `HWND` is re-referenced here for the diagnostics recorder above.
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

/// AppState handed to Tauri commands.
#[cfg(windows)]
struct AppState {
    child_hwnd: std::sync::Mutex<Option<isize>>,
    parent_hwnd: std::sync::Mutex<isize>,
}

/// Renders the shared composer graph onto the preview child HWND until the
/// process exits. One thread owns the host (spike-proven model); slot
/// positioning happens on the command thread via `place_child_slot`, which
/// needs no GPU state.
#[cfg(windows)]
fn render_loop(mut host: lumen_render::WinPreviewSurfaceHost) {
    use lumen_render::{FrameInput, SurfaceHost, ZoomState};
    use std::sync::atomic::Ordering;

    let mut composer = match host.build_composer() {
        Ok(composer) => composer,
        Err(e) => {
            eprintln!("[lumen] composer unavailable: {e}");
            return;
        }
    };
    let canvas = placeholder_canvas();
    loop {
        let input = FrameInput {
            canvas: &canvas,
            video: None, // M1-2 wires the decoder here
            zoom: ZoomState::default(),
            cursor: None,
            webcam: None,
        };
        if let Err(e) = host.render_frame(&mut composer, &input) {
            eprintln!("[lumen] render: {e}");
            std::thread::sleep(std::time::Duration::from_millis(100));
        } else if let Some(d) = DIAG.get() {
            let idx = d.size_idx.load(Ordering::Relaxed);
            let mut last = d.last_present.lock().expect("last_present lock");
            let now = std::time::Instant::now();
            match *last {
                // First frame of a new sweep block absorbs the resize burst.
                Some((prev_idx, prev)) if prev_idx == idx => {
                    d.intervals
                        .lock()
                        .expect("intervals lock")
                        .push((idx, (now - prev).as_secs_f64() * 1000.0));
                    *last = Some((idx, now));
                }
                _ => *last = Some((idx, now)),
            }
        }
        // AutoVsync paces `present`; this yield only bounds the error path.
        std::thread::sleep(std::time::Duration::from_millis(4));
    }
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
                report_ready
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
                std::thread::spawn(move || render_loop(host));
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
