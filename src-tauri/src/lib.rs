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
fn render_loop(
    mut host: lumen_render::WinPreviewSurfaceHost,
    handle: tauri::AppHandle,
    muted: bool,
) {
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

    // M1-2 slice 3: play the standard sample package (video + audio) through
    // the AudioClock when present; otherwise stay on the gradient placeholder.
    // Missing files degrade gracefully to the placeholder.
    let samples_dir = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../.scratch/samples/lumen-sample.lumenproj"
    );
    let video_path = std::path::PathBuf::from(format!("{samples_dir}/media/screen-000.mp4"));
    let audio_path = std::path::PathBuf::from(format!("{samples_dir}/media/mic.wav"));
    let mut playback: Option<(
        lumen_media::PlaybackEngine,
        lumen_media::AudioClock,
        i64, // duration_us
    )> = if video_path.exists() && audio_path.exists() {
        match try_open_playback(&video_path, &audio_path, muted) {
            Ok(opened) => Some(opened),
            Err(e) => {
                eprintln!("[lumen] playback unavailable, placeholder stays: {e}");
                None
            }
        }
    } else {
        None
    };

    let mut last_video: Option<lumen_media::DecodedFrame> = None;
    let mut last_present_at: Option<std::time::Instant> = None;
    loop {
        // Audio-clock presentation: advance the decode position to the clock
        // and stop rendering once the 30 s sample has fully played out (the
        // window freezes on the last frame; reopening replays).
        let video = match playback.as_mut() {
            None => None,
            Some((engine, clock, duration_us)) => {
                let t = clock.position_us().min(*duration_us);
                match engine.present_at(t) {
                    Ok(frame) => Some(frame),
                    Err(e) => {
                        eprintln!("[lumen] present: {e}");
                        std::thread::sleep(std::time::Duration::from_millis(200));
                        last_video.clone()
                    }
                }
            }
        };
        if let Some(frame) = &video {
            last_video = Some(frame.clone());
        }

        // Playback exit-gate sampling (LUMEN_DIAG_PLAYBACK=1): A/V error =
        // presented pts vs audio position now (decode latency included),
        // plus present-to-present intervals. The measurement window ends
        // early when the audio clock saturates at EOF.
        if let Some(pd) = diag::playback_diag() {
            if pd.started.elapsed() < pd.duration {
                let audio_now = playback
                    .as_ref()
                    .map(|(_, clock, _)| clock.position_us())
                    .unwrap_or(-1);
                let frame_pts = video.as_ref().map(|f| f.pts_us).unwrap_or(-1);
                let now = std::time::Instant::now();
                let interval_ms = last_present_at
                    .map(|p| (now - p).as_secs_f64() * 1000.0)
                    .unwrap_or(16.7);
                last_present_at = Some(now);
                pd.samples.lock().expect("playback samples lock").push((
                    audio_now,
                    frame_pts,
                    interval_ms,
                ));
            } else if !pd.reported.swap(true, Ordering::SeqCst) {
                let samples = pd.samples.lock().expect("playback samples lock");
                let errors: Vec<i64> = samples.iter().map(|(audio, pts, _)| pts - audio).collect();
                let intervals: Vec<f64> = samples.iter().map(|(_, _, ms)| *ms).collect();
                let frames = intervals.len();
                let elapsed_secs = pd.started.elapsed().as_secs_f64();
                let fps = frames as f64 / elapsed_secs.max(1e-9);
                drop(samples);
                let report = serde_json::json!({
                    "protocol": "LUMEN_DIAG_PLAYBACK=1 (muted clock, self-exiting)",
                    "gates": {
                        "fps_ge_55": fps >= 55.0,
                        "av_p95_within_16ms": diag::av_error_block(&errors)["gate_p95_pass_16ms"],
                        "pass": fps >= 55.0
                            && diag::av_error_block(&errors)["gate_p95_pass_16ms"]
                                == serde_json::Value::Bool(true),
                    },
                    "fps_block": diag::fps_block(&intervals, elapsed_secs, (0, 0)),
                    "av_errors": diag::av_error_block(&errors),
                    "fps": fps,
                });
                let out_dir = std::path::Path::new(".scratch/diag");
                let _ = std::fs::create_dir_all(out_dir);
                let path = out_dir.join("playback-report.json");
                let written = std::fs::write(
                    &path,
                    serde_json::to_string_pretty(&report).unwrap_or_default(),
                );
                eprintln!(
                    "[lumen-diag] playback gates pass={} fps={fps} report={:?} ({written:?})",
                    report["gates"]["pass"],
                    path.display()
                );
                handle.exit(0);
                return;
            }
        }
        // Build this vsync's frame input (borrow the decoded planes).
        let present_frame = video.as_ref().or(last_video.as_ref());
        let rendered = if let Some(frame) = present_frame {
            let nv12 = lumen_render::Nv12Frame {
                width: frame.width,
                height: frame.height,
                y: &frame.y,
                y_stride: frame.y_stride,
                uv: &frame.uv,
                uv_stride: frame.uv_stride,
            };
            let input = FrameInput {
                canvas: &canvas,
                video: Some(nv12),
                zoom: ZoomState::default(),
                cursor: None,
                webcam: None,
            };
            host.render_frame(&mut composer, &input)
        } else {
            let input = FrameInput {
                canvas: &canvas,
                video: None,
                zoom: ZoomState::default(),
                cursor: None,
                webcam: None,
            };
            host.render_frame(&mut composer, &input)
        };

        if let Err(e) = rendered {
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

/// Opens the sample video + audio as a playback session: the AudioClock is
/// the master (real sound), video presents against it.
fn try_open_playback(
    video_path: &std::path::Path,
    audio_path: &std::path::Path,
    muted: bool,
) -> Result<(lumen_media::PlaybackEngine, lumen_media::AudioClock, i64), String> {
    use std::sync::Arc;
    use std::sync::Mutex as StdMutex;

    let dec = lumen_media::open_decoder(video_path).map_err(|e| e.to_string())?;
    let duration_us = dec.info().duration_us;
    let engine = lumen_media::PlaybackEngine::new(dec);

    let wav_bytes = std::fs::read(audio_path).map_err(|e| e.to_string())?;
    let pcm = lumen_media::parse_pcm_mono(&wav_bytes).map_err(|e| e.to_string())?;
    let clock = lumen_media::AudioClock::start(
        Arc::new(StdMutex::new(pcm.samples)),
        pcm.sample_rate,
        muted,
    )
    .map_err(|e| e.to_string())?;
    Ok((engine, clock, duration_us))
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
                diag::init_playback_diag();
                let muted = std::env::var("LUMEN_DIAG_PLAYBACK").ok().as_deref() == Some("1")
                    || std::env::var("LUMEN_DIAG").ok().as_deref() == Some("1");
                let handle = app.handle().clone();
                std::thread::spawn(move || render_loop(host, handle, muted));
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
