//! Playback wiring (M1-2/M1-3/M1-4): render loop presents `Arc<DecodedFrame>`
//! against the lock-free `AudioClock` through the shared composer, borrowing
//! live IR state without per-frame full IR cloning.

use lumen_ir::{Background, BackgroundKind, Canvas};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

pub(crate) struct PlaybackSession {
    pub(crate) engine: lumen_media::PlaybackEngine,
    pub(crate) clock: lumen_media::AudioClock,
    pub(crate) duration_us: i64,
    pub(crate) pos_handle: Arc<AtomicI64>,
}

impl PlaybackSession {
    pub fn start_playback(&mut self) -> Result<(), String> {
        let handle = self.clock.position_handle();
        self.engine
            .start_playback(handle)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    pub fn frame_at_or_before(&mut self, audio_us: i64) -> Option<Arc<lumen_media::DecodedFrame>> {
        self.engine.frame_at_or_before(audio_us)
    }

    pub fn open(
        video_path: &std::path::Path,
        audio_path: &std::path::Path,
        muted: bool,
    ) -> Result<Self, String> {
        let dec = lumen_media::open_decoder(video_path).map_err(|e| e.to_string())?;
        let duration_us = dec.info().duration_us;
        let engine = lumen_media::PlaybackEngine::new(dec);
        let wav_bytes = std::fs::read(audio_path).map_err(|e| e.to_string())?;
        let pcm = lumen_media::parse_pcm_mono(&wav_bytes).map_err(|e| e.to_string())?;
        let samples: Arc<[f32]> = Arc::from(pcm.samples);
        let clock = lumen_media::AudioClock::start(samples, pcm.sample_rate, muted)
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

    pub fn seek_to(&mut self, timeline_us: i64) {
        self.clock.seek_to(timeline_us.clamp(0, self.duration_us));
    }

    pub fn toggle_pause(&self) -> bool {
        let next = !self.clock.is_paused();
        self.clock.set_paused(next);
        next
    }
}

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
    use tauri::Emitter as _;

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
    let fallback_canvas = placeholder_canvas();
    let mut last_video: Option<Arc<lumen_media::DecodedFrame>> = None;
    let mut last_present_at: Option<std::time::Instant> = None;
    let mut last_playhead_emit = std::time::Instant::now() - std::time::Duration::from_millis(200);

    if let Some(session) = playback.lock().expect("playback lock").as_mut()
        && let Err(e) = session.start_playback()
    {
        eprintln!("[lumen] prefetch pipeline failed to start: {e}");
    }

    loop {
        let clock_pos = playback
            .lock()
            .expect("playback lock")
            .as_ref()
            .map_or(-1_i64, |s| s.position_us());

        // Borrow `&ProjectIr` inside `try_lock` (never clone the whole IR at 60 Hz).
        let (canvas, source_us, zoom, webcam, subtitle) = if let Ok(guard) = timeline.try_lock() {
            if let Some(session) = guard.as_ref() {
                let ir = session.session_ir();
                let screen_id = ir
                    .materials
                    .iter()
                    .find(|(_, m)| m.kind == lumen_ir::MaterialKind::ScreenVideo)
                    .map(|(id, _)| id.as_str())
                    .unwrap_or("m_screen");
                let tl_dur = lumen_ir::timeline_duration(ir).0.max(1);
                let tl_us = clock_pos.max(0).min(tl_dur);
                let src_us =
                    lumen_ir::project_timeline_to_source(ir, screen_id, lumen_ir::TimeUs(tl_us))
                        .map_or(tl_us, |t| t.0);
                let z = lumen_ir::eval_zoom(ir, screen_id, lumen_ir::TimeUs(src_us));
                let c = lumen_ir::eval_camera(ir, lumen_ir::TimeUs(tl_us)).map(|cam| {
                    lumen_render::WebcamOverlay {
                        preferred: cam.preferred,
                        dwell_us: cam.dwell_us,
                        layout: cam.layout,
                    }
                });
                let sub = lumen_ir::eval_subtitle(ir, lumen_ir::TimeUs(tl_us));
                (
                    ir.canvas.clone(),
                    src_us,
                    ZoomState {
                        center_x: z.center_x,
                        center_y: z.center_y,
                        scale: z.scale,
                    },
                    c,
                    sub,
                )
            } else {
                (
                    fallback_canvas.clone(),
                    clock_pos.max(0),
                    ZoomState::default(),
                    None,
                    None,
                )
            }
        } else {
            (
                fallback_canvas.clone(),
                clock_pos.max(0),
                ZoomState::default(),
                None,
                None,
            )
        };

        let video = {
            let mut guard = playback.lock().expect("playback lock");
            guard
                .as_mut()
                .and_then(|session| session.frame_at_or_before(source_us.min(session.duration_us)))
        };
        if let Some(frame) = video.clone() {
            last_video = Some(frame);
        }

        if last_playhead_emit.elapsed() >= std::time::Duration::from_millis(100) {
            last_playhead_emit = std::time::Instant::now();
            let _ = handle.emit("playhead", clock_pos);
        }

        if let Some(pd) = crate::diag::playback_diag() {
            if pd.started.elapsed() < pd.duration {
                let frame_pts = video.as_ref().map(|f| f.pts_us).unwrap_or(-1);
                let now = std::time::Instant::now();
                let interval_ms = last_present_at
                    .map(|p| (now - p).as_secs_f64() * 1000.0)
                    .unwrap_or(16.7);
                last_present_at = Some(now);
                pd.samples.lock().expect("playback samples lock").push((
                    clock_pos,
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

        let present_frame = video.as_deref().or(last_video.as_deref());
        let rendered = if let Some(frame) = present_frame {
            let input = FrameInput {
                canvas: &canvas,
                video: Some(lumen_render::Nv12Frame {
                    width: frame.width,
                    height: frame.height,
                    y: &frame.y,
                    y_stride: frame.y_stride,
                    uv: &frame.uv,
                    uv_stride: frame.uv_stride,
                }),
                zoom,
                cursor: None,
                webcam,
                subtitle,
            };
            host.render_frame(&mut composer, &input)
        } else {
            let input = FrameInput {
                canvas: &canvas,
                video: None,
                zoom: ZoomState::default(),
                cursor: None,
                webcam: None,
                subtitle,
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
        // AutoVsync paces `present()`; no unconditional sleep on the happy path.
    }
}
