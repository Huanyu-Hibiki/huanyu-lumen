//! Playback wiring (M1-2 slice 3): the render loop presents frames against
//! the AudioClock through the shared composer, with diagnostics sampling.
//! The playback session lives in `Arc<Mutex<…>>` so the timeline commands
//! can read the clock position (timeline playhead) on other threads.

use lumen_ir::{Background, BackgroundKind, Canvas};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

/// One playback session: engine + master clock + duration. Owned by the
/// shell (`Arc<Mutex<…>>`); the render thread presents, commands read.
pub(crate) struct PlaybackSession {
    pub(crate) engine: lumen_media::PlaybackEngine,
    /// Keeps the cpal stream alive; audio position reads go through
    /// `pos_handle`. (Clippy would flag it unread — the lifetime IS the job.)
    #[allow(dead_code)]
    pub(crate) clock: lumen_media::AudioClock,
    pub(crate) duration_us: i64,
    pub(crate) pos_handle: Arc<AtomicI64>,
}

impl PlaybackSession {
    /// P0 prefetch pipeline (M1-3 slice 4): puts the engine worker into
    /// decode-ahead mode against the audio clock.
    pub fn start_playback(&mut self) -> Result<(), String> {
        let handle = self.clock.position_handle();
        self.engine
            .start_playback(handle)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Latest decoded frame at-or-before `audio_us` (never waits for decode;
    /// `None` while the prefetch buffer is still filling).
    pub fn frame_at_or_before(&mut self, audio_us: i64) -> Option<lumen_media::DecodedFrame> {
        self.engine.frame_at_or_before(audio_us)
    }
}

impl PlaybackSession {
    /// Opens the sample video + audio as a playback session: the AudioClock
    /// is the master (real sound when unmuted), video presents against it.
    pub fn open(
        video_path: &std::path::Path,
        audio_path: &std::path::Path,
        muted: bool,
    ) -> Result<Self, String> {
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
        let pos_handle = clock.position_handle();
        Ok(Self {
            engine,
            clock,
            duration_us,
            pos_handle,
        })
    }

    pub fn position_us(&self) -> i64 {
        self.pos_handle.load(Ordering::Acquire)
    }
}

/// Placeholder stage until playback opens: the standard sample-pack canvas
/// literal (same gradient the golden tests pin).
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

/// Renders the shared composer graph onto the preview child HWND until the
/// process exits. One thread owns the host (spike-proven model); the
/// playback session is shared with the timeline commands via `Arc<Mutex>`.
#[cfg(windows)]
pub(crate) fn render_loop(
    mut host: lumen_render::WinPreviewSurfaceHost,
    handle: tauri::AppHandle,
    muted: bool,
    playback: Arc<Mutex<Option<PlaybackSession>>>,
    timeline: Arc<Mutex<Option<crate::timeline_session::TimelineSession>>>,
) {
    use lumen_render::{FrameInput, SurfaceHost, ZoomState};
    use std::sync::atomic::Ordering as AtomicOrdering;

    // Open Media Foundation resources on THIS (MTA) thread: the Tauri main
    // thread runs STA and cannot host them (RPC_E_CHANGED_MODE).
    let opened = PlaybackSession::open(
        &std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../.scratch/samples/lumen-sample.lumenproj/media/screen-000.mp4"
        )),
        &std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../.scratch/samples/lumen-sample.lumenproj/media/mic.wav"
        )),
        muted,
    );
    match opened {
        Ok(session) => {
            *playback.lock().expect("playback lock") = Some(session);
            eprintln!("[lumen] playback session opened (muted={muted})");
        }
        Err(e) => eprintln!("[lumen] playback unavailable: {e}"),
    }

    let mut composer = match host.build_composer() {
        Ok(composer) => composer,
        Err(e) => {
            eprintln!("[lumen] composer unavailable: {e}");
            return;
        }
    };
    let canvas = placeholder_canvas();

    let mut last_video: Option<lumen_media::DecodedFrame> = None;
    let mut last_present_at: Option<std::time::Instant> = None;
    let mut last_playhead_emit = std::time::Instant::now() - std::time::Duration::from_millis(200);
    use tauri::Emitter as _;

    // P0 prefetch pipeline (M1-3 slice 4): the engine worker self-drives
    // decode-ahead against the audio clock; the render thread presents the
    // latest ready frame at-or-before the clock and NEVER waits for decode.
    if let Some(session) = playback.lock().expect("playback lock").as_mut() {
        if let Err(e) = session.start_playback() {
            eprintln!("[lumen] prefetch pipeline failed to start: {e}");
        }
    }

    loop {
        // Audio-clock presentation (prefetch): pick the latest ready frame
        // at-or-before the clock; stop rendering once the 30 s sample has
        // fully played out (the window freezes; reopening replays).
        let video = {
            let mut guard = playback.lock().expect("playback lock");
            match guard.as_mut() {
                None => None,
                Some(session) => {
                    let t = session.position_us().min(session.duration_us);
                    session.frame_at_or_before(t)
                }
            }
        };
        if let Some(frame) = &video {
            last_video = Some(frame.clone());
        }

        // Playhead push (M1-3 slice 5): 10 Hz to the webview UI (vsync-rate
        // pushes would re-enter the IPC path too hot).
        if last_playhead_emit.elapsed() >= std::time::Duration::from_millis(100) {
            last_playhead_emit = std::time::Instant::now();
            let pos = playback
                .lock()
                .expect("playback lock")
                .as_ref()
                .map_or(-1_i64, |s| s.position_us());
            let _ = handle.emit("playhead", pos);
        }

        // Playback exit-gate sampling (LUMEN_DIAG_PLAYBACK=1): A/V error =
        // presented pts vs audio position now (decode latency included),
        // plus present-to-present intervals.
        if let Some(pd) = crate::diag::playback_diag() {
            if pd.started.elapsed() < pd.duration {
                let audio_now = playback
                    .lock()
                    .expect("playback lock")
                    .as_ref()
                    .map_or(-1, |s| s.position_us());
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
            } else if !pd.reported.swap(true, AtomicOrdering::SeqCst) {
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
                        "av_p95_within_16ms": crate::diag::av_error_block(&errors)["gate_p95_pass_16ms"],
                        "pass": fps >= 55.0
                            && crate::diag::av_error_block(&errors)["gate_p95_pass_16ms"]
                                == serde_json::Value::Bool(true),
                    },
                    "fps_block": crate::diag::fps_block(&intervals, elapsed_secs, (0, 0)),
                    "av_errors": crate::diag::av_error_block(&errors),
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
        // Build this vsync's frame input (borrow the decoded planes) and pull
        // live IR zoom/camera state without blocking the render thread.
        let present_frame = video.as_ref().or(last_video.as_ref());
        let (zoom, webcam) = match present_frame.and_then(|f| {
            timeline
                .try_lock()
                .ok()
                .and_then(|g| g.as_ref().map(|s| (f.pts_us, s.ir_snapshot())))
        }) {
            Some((pts_us, ir)) => {
                let screen_id = ir
                    .materials
                    .iter()
                    .find(|(_, m)| m.kind == lumen_ir::MaterialKind::ScreenVideo)
                    .map(|(id, _)| id.as_str())
                    .unwrap_or("m_screen");
                let z = lumen_ir::eval_zoom(&ir, screen_id, lumen_ir::TimeUs(pts_us));
                let c = lumen_ir::eval_camera(&ir, lumen_ir::TimeUs(pts_us)).map(|cam| {
                    lumen_render::WebcamOverlay {
                        preferred: cam.preferred,
                        dwell_us: cam.dwell_us,
                        layout: cam.layout,
                    }
                });
                (
                    ZoomState {
                        center_x: z.center_x,
                        center_y: z.center_y,
                        scale: z.scale,
                    },
                    c,
                )
            }
            None => (ZoomState::default(), None),
        };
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
                zoom,
                cursor: None,
                webcam,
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
        } else if let Some(d) = crate::DIAG.get() {
            let idx = d.size_idx.load(AtomicOrdering::Relaxed);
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
