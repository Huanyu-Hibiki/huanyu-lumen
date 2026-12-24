//! Playback wiring (M1-2/M1-3/M1-4): render loop presents `Arc<DecodedFrame>`
//! against the lock-free `AudioClock` through the shared composer, borrowing
//! live IR state without per-frame full IR cloning.

use lumen_ir::MaterialKind;
use std::sync::Arc;
#[cfg(any(windows, target_os = "macos"))]
use std::sync::Mutex;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};

static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

pub struct PlaybackSession {
    pub(crate) engine: lumen_media::PlaybackEngine,
    pub(crate) clock: lumen_media::AudioClock,
    pub(crate) duration_us: i64,
    pub(crate) pos_handle: Arc<AtomicI64>,
    #[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
    pub(crate) generation: u64,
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
            generation: NEXT_GENERATION.fetch_add(1, Ordering::Relaxed),
        })
    }

    /// Opens playback for any verified `.lumenproj`, synthesizing a silent clock
    /// buffer when neither `mic` nor `system` audio is present.
    pub fn open_project(
        project_root: &std::path::Path,
        ir: &lumen_ir::ProjectIr,
        muted: bool,
    ) -> Result<Self, String> {
        let screen = ir
            .materials
            .values()
            .find(|m| m.kind == MaterialKind::ScreenVideo)
            .ok_or_else(|| "project has no screen_video material".to_string())?;
        let video_path = project_root.join(&screen.rel_path);
        // Open MF decoder on a fresh MTA thread so STA callers never hit RPC_E_CHANGED_MODE.
        let dec = std::thread::Builder::new()
            .name("lumen-open-decoder".into())
            .spawn(move || lumen_media::open_decoder(&video_path))
            .map_err(|e| format!("spawn open_decoder: {e}"))?
            .join()
            .map_err(|_| "open_decoder thread panicked".to_string())?
            .map_err(|e| e.to_string())?;
        let duration_us = lumen_ir::timeline_duration(ir).0.max(1);
        let engine = lumen_media::PlaybackEngine::new(dec);
        let audio_mat = ir
            .materials
            .values()
            .find(|m| m.kind == MaterialKind::MicAudio)
            .or_else(|| {
                ir.materials
                    .values()
                    .find(|m| m.kind == MaterialKind::SystemAudio)
            });
        let (mut samples, sample_rate) = audio_mat
            .and_then(|m| {
                let bytes = std::fs::read(project_root.join(&m.rel_path)).ok()?;
                let pcm = lumen_media::parse_pcm_mono(&bytes).ok()?;
                Some((pcm.samples, pcm.sample_rate.max(8_000)))
            })
            .unwrap_or_else(|| (Vec::new(), 48_000));
        let target_len =
            ((duration_us as u128 * u128::from(sample_rate)) / 1_000_000).max(480) as usize;
        if samples.len() < target_len {
            samples.resize(target_len, 0.0);
        }
        let clock = lumen_media::AudioClock::start(Arc::from(samples), sample_rate, muted)
            .map_err(|e| e.to_string())?;
        let pos_handle = clock.position_handle();
        Ok(Self {
            engine,
            clock,
            duration_us,
            pos_handle,
            generation: NEXT_GENERATION.fetch_add(1, Ordering::Relaxed),
        })
    }

    pub fn set_paused(&self, paused: bool) {
        self.clock.set_paused(paused);
    }

    pub fn is_paused(&self) -> bool {
        self.clock.is_paused()
    }

    pub fn duration_us(&self) -> i64 {
        self.duration_us
    }

    pub fn position_us(&self) -> i64 {
        self.pos_handle.load(Ordering::Acquire)
    }

    pub fn seek_to(&mut self, timeline_us: i64) {
        self.clock.seek_to(timeline_us.clamp(0, self.duration_us));
    }

    pub fn toggle_pause(&mut self) -> bool {
        if self.clock.is_paused() {
            if self.position_us() >= self.duration_us.saturating_sub(50_000) {
                self.seek_to(0);
            }
            self.clock.set_paused(false);
            false
        } else {
            self.clock.set_paused(true);
            true
        }
    }
}

#[cfg(windows)]
pub(crate) type LiveSurfaceHost = lumen_render::WinPreviewSurfaceHost;
#[cfg(target_os = "macos")]
pub(crate) type LiveSurfaceHost = lumen_render::MacMetalSurfaceHost;

#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn render_loop(
    mut host: LiveSurfaceHost,
    handle: tauri::AppHandle,
    muted: bool,
    start_paused: bool,
    playback: Arc<Mutex<Option<PlaybackSession>>>,
    timeline: Arc<Mutex<Option<crate::timeline_session::TimelineSession>>>,
) {
    use lumen_render::{FrameInput, SurfaceHost, ZoomState};
    use std::sync::atomic::Ordering as AtomicOrdering;
    use tauri::Emitter as _;

    let initial_target = timeline
        .lock()
        .expect("timeline lock")
        .as_ref()
        .map(|s| (s.root().to_path_buf(), s.ir_snapshot()));
    if let Some((root, ir)) = initial_target {
        match PlaybackSession::open_project(&root, &ir, muted) {
            Ok(session) => {
                if start_paused {
                    session.set_paused(true);
                }
                *playback.lock().expect("playback lock") = Some(session);
                eprintln!("[lumen] playback session opened (muted={muted}, paused={start_paused})");
            }
            Err(e) => eprintln!("[lumen] playback unavailable: {e}"),
        }
    }

    let mut composer = match host.build_composer() {
        Ok(composer) => composer,
        Err(e) => {
            eprintln!("[lumen] composer unavailable: {e}");
            return;
        }
    };
    let fallback_canvas = crate::playback_camera::placeholder_canvas();
    let mut last_video: Option<Arc<lumen_media::DecodedFrame>> = None;
    let mut last_generation = 0_u64;
    let mut cam_state = crate::playback_camera::LiveCameraState::default();
    let mut last_present_at: Option<std::time::Instant> = None;
    let mut last_playhead_emit = std::time::Instant::now() - std::time::Duration::from_millis(200);

    if let Some(session) = playback.lock().expect("playback lock").as_mut()
        && let Err(e) = session.start_playback()
    {
        eprintln!("[lumen] prefetch pipeline failed to start: {e}");
    }

    loop {
        let (clock_pos, current_gen, is_paused, dur_us, has_session) = playback
            .lock()
            .expect("playback lock")
            .as_ref()
            .map_or((-1_i64, 0_u64, true, 0_i64, false), |s| {
                (
                    s.position_us(),
                    s.generation,
                    s.is_paused(),
                    s.duration_us(),
                    true,
                )
            });
        let has_timeline = timeline.try_lock().is_ok_and(|g| g.is_some());
        if !has_session && !has_timeline {
            if last_generation != 0 {
                last_video = None;
                last_generation = 0;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
            continue;
        }
        if current_gen != last_generation {
            last_video = None;
            last_generation = current_gen;
        }

        // Borrow `&ProjectIr` inside `try_lock` (never clone the whole IR at 60 Hz).
        let (
            canvas,
            source_us,
            screen_origin_us,
            cam_origin_delta,
            cursor_style,
            cursor_path,
            zoom,
            eval_cam,
            cam_path,
            annotations,
            subtitle,
        ) = if let Ok(guard) = timeline.try_lock()
            && let Some(session) = guard.as_ref()
        {
            let ir = session.session_ir();
            let screen_mat = ir
                .materials
                .iter()
                .find(|(_, m)| m.kind == lumen_ir::MaterialKind::ScreenVideo);
            let screen_id = screen_mat.map(|(id, _)| id.as_str()).unwrap_or("m_screen");
            let scr_origin = screen_mat.map_or(0_i64, |(_, m)| m.origin_us.0);
            let cam_mat = ir
                .materials
                .values()
                .find(|m| m.kind == lumen_ir::MaterialKind::CameraVideo);
            let cam_path = cam_mat.map(|m| session.root().join(&m.rel_path));
            let cam_delta = scr_origin.saturating_sub(cam_mat.map_or(0_i64, |m| m.origin_us.0));
            let tl_dur = lumen_ir::timeline_duration(ir).0.max(1);
            let tl_us = clock_pos.max(0).min(tl_dur);
            let src_us =
                lumen_ir::project_timeline_to_source(ir, screen_id, lumen_ir::TimeUs(tl_us))
                    .map_or(tl_us, |t| t.0);
            let z = lumen_ir::eval_zoom(ir, screen_id, lumen_ir::TimeUs(src_us));
            let c = lumen_ir::eval_camera(ir, lumen_ir::TimeUs(tl_us));
            let sub = lumen_ir::eval_subtitle(ir, lumen_ir::TimeUs(tl_us));
            let anns = lumen_ir::eval_annotations(ir, screen_id, lumen_ir::TimeUs(src_us));
            (
                ir.canvas.clone(),
                src_us,
                scr_origin,
                cam_delta,
                ir.cursor,
                Some(session.root().join(&ir.telemetry.input)),
                ZoomState {
                    center_x: z.center_x,
                    center_y: z.center_y,
                    scale: z.scale,
                },
                c,
                cam_path,
                anns,
                sub,
            )
        } else {
            (
                fallback_canvas.clone(),
                clock_pos.max(0),
                0,
                0,
                lumen_ir::CursorStyle {
                    visible: false,
                    smoothing: 0.0,
                    size_scale: 1.0,
                    click_ripple: false,
                },
                None,
                ZoomState::default(),
                None,
                None,
                Vec::new(),
                None,
            )
        };
        cam_state.sync_project(current_gen, cam_path);
        cam_state.sync_cursor_path(cursor_path);
        let cursor =
            cam_state.sample_cursor(source_us.saturating_add(screen_origin_us), cursor_style);
        let webcam = eval_cam.map(|c| lumen_render::WebcamOverlay {
            preferred: c.preferred,
            dwell_us: c.dwell_us,
            layout: c.layout,
            mirror: c.mirror,
            circular: c.circular,
        });
        let (cam_frame, cam_matte) = eval_cam
            .map(|c| {
                cam_state.sample(
                    c.source_us.0.saturating_add(cam_origin_delta).max(0),
                    c.cutout,
                )
            })
            .unwrap_or((None, None));
        let camera_video = cam_frame.map(|f| lumen_render::Nv12Frame {
            width: f.width,
            height: f.height,
            y: &f.y,
            y_stride: f.y_stride,
            uv: &f.uv,
            uv_stride: f.uv_stride,
        });
        let camera_matte = cam_matte.map(|m| lumen_render::AlphaMatteFrame {
            width: m.width,
            height: m.height,
            alpha: &m.alpha,
        });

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
            let _ = handle.emit(
                "playback_state",
                serde_json::json!({
                    "position_us": clock_pos.max(0),
                    "paused": is_paused,
                    "duration_us": dur_us,
                }),
            );
        }

        let frame_pts = video.as_ref().map(|f| f.pts_us).unwrap_or(-1);
        if crate::playback_camera::maybe_record_playback_diag(
            &handle,
            clock_pos,
            frame_pts,
            &mut last_present_at,
        ) {
            return;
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
                cursor,
                webcam,
                camera_video,
                camera_matte,
                annotations: &annotations,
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
                camera_video: None,
                camera_matte: None,
                annotations: &[],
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
