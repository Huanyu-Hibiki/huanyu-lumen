//! Playback wiring (M1-2 slice 3): the render loop presents frames against
//! the AudioClock through the shared composer, with diagnostics sampling.
//! Split out of lib.rs to honour the 400-line guardrail hint.

use lumen_ir::{Background, BackgroundKind, Canvas};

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
/// process exits. One thread owns the host (spike-proven model); slot
/// positioning happens on the command thread via `place_child_slot`, which
/// needs no GPU state.
#[cfg(windows)]
pub fn render_loop(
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
        if let Some(pd) = crate::diag::playback_diag() {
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
        } else if let Some(d) = crate::DIAG.get() {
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
#[cfg(windows)]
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
