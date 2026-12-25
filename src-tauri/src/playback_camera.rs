//! Optional live camera frame, AI portrait matte, and cursor track cache for `render_loop`.

use std::path::PathBuf;

use lumen_ir::{CursorStyle, CursorTrack};
use lumen_media::{
    AlphaMatte, DecodedFrame, FrameDecoder, PortraitMatteSeam, open_decoder, open_default_matting,
};

#[derive(Default)]
pub(crate) struct LiveCameraState {
    bound_generation: u64,
    camera_path: Option<PathBuf>,
    decoder: Option<Box<dyn FrameDecoder>>,
    last_frame: Option<DecodedFrame>,
    matte_engine: Option<Box<dyn PortraitMatteSeam>>,
    last_matte_pts: Option<i64>,
    last_matte: Option<AlphaMatte>,
    cursor_path: Option<PathBuf>,
    cursor_track: CursorTrack,
}

impl LiveCameraState {
    pub(crate) fn sync_project(&mut self, generation: u64, path: Option<PathBuf>) {
        if self.bound_generation == generation && self.camera_path == path {
            return;
        }
        self.bound_generation = generation;
        self.camera_path = path.clone();
        self.decoder = path.and_then(|p| p.is_file().then(|| open_decoder(&p).ok()).flatten());
        self.last_frame = None;
        self.last_matte_pts = None;
        self.last_matte = None;
    }

    pub(crate) fn sync_cursor_path(&mut self, path: Option<PathBuf>) {
        if self.cursor_path == path {
            return;
        }
        self.cursor_path = path.clone();
        self.cursor_track = path
            .and_then(|p| std::fs::read(p).ok())
            .map(|b| CursorTrack::parse_jsonl(&b))
            .unwrap_or_default();
    }

    pub(crate) fn cursor_track(&self) -> &CursorTrack {
        &self.cursor_track
    }

    pub(crate) fn sample_cursor(
        &self,
        recording_us: i64,
        style: CursorStyle,
    ) -> Option<lumen_render::CursorOverlay> {
        self.cursor_track
            .sample_at(recording_us, &style)
            .map(|c| lumen_render::CursorOverlay {
                u: c.u,
                v: c.v,
                style,
                ripple: c.ripple,
            })
    }

    pub(crate) fn sample(
        &mut self,
        source_us: i64,
        cutout: bool,
    ) -> (Option<&DecodedFrame>, Option<&AlphaMatte>) {
        let Some(dec) = self.decoder.as_mut() else {
            return (None, None);
        };
        let need_seek = match &self.last_frame {
            None => true,
            Some(prev) => source_us < prev.pts_us - 20_000 || source_us - prev.pts_us > 1_500_000,
        };
        if need_seek {
            if let Ok(frame) = dec.seek_and_read(source_us) {
                self.last_frame = Some(frame);
            }
        }
        while let Some(prev) = &self.last_frame {
            if prev.pts_us >= source_us - 20_000 {
                break;
            }
            let prev_pts = prev.pts_us;
            match dec.read_sequential() {
                Ok(Some(next)) if next.pts_us > prev_pts => self.last_frame = Some(next),
                _ => break,
            }
        }
        let Some(frame) = self.last_frame.as_ref() else {
            return (None, None);
        };
        if cutout {
            // Cache by `pts_us` regardless of Ok/Err so failed DirectML calls
            // are not retried 60 times/sec on the same frame.
            if self.last_matte_pts != Some(frame.pts_us) {
                let eng = self.matte_engine.get_or_insert_with(open_default_matting);
                self.last_matte = eng.compute_matte(frame).ok();
                self.last_matte_pts = Some(frame.pts_us);
            }
            (Some(frame), self.last_matte.as_ref())
        } else {
            (Some(frame), None)
        }
    }
}

pub(crate) fn to_webcam_overlay(c: lumen_ir::EvaluatedCamera) -> lumen_render::WebcamOverlay {
    lumen_render::WebcamOverlay {
        preferred: c.preferred,
        dwell_us: c.dwell_us,
        layout: c.layout,
        mirror: c.mirror,
        circular: c.circular,
        split_top: c.split_top,
    }
}

pub(crate) fn resolve_live_viewport(
    ir: &lumen_ir::ProjectIr,
    cursor_track: &CursorTrack,
    screen_id: &str,
    src_us: i64,
    video_aspect: f32,
    eval_cam: Option<lumen_ir::EvaluatedCamera>,
) -> lumen_ir::ViewportCrop {
    let (cam_layout, has_cam) = match eval_cam {
        Some(c) if c.split_top => ("split_top", true),
        Some(c) if c.layout.size >= 0.999 && c.layout.margin <= 0.001 => ("fullscreen", true),
        Some(_) => ("pip_auto_avoid", true),
        None => ("hidden", false),
    };
    let stage = lumen_ir::resolve_stage_layout(&ir.canvas, video_aspect, cam_layout, has_cam);
    lumen_ir::eval_reframe_viewport(
        ir,
        cursor_track,
        screen_id,
        lumen_ir::TimeUs(src_us),
        video_aspect,
        &stage,
    )
}

pub(crate) fn placeholder_canvas() -> lumen_ir::Canvas {
    lumen_ir::Canvas {
        width: 1920,
        height: 1080,
        fps: 60,
        aspect: "16:9".into(),
        background: lumen_ir::Background {
            kind: lumen_ir::BackgroundKind::Gradient,
            angle_deg: 135,
            stops: vec!["#131b2e".into(), "#090d17".into()],
        },
        padding_ratio: 0.06,
        corner_radius_px: 16.0,
        shadow_intensity: 0.35,
        framing_mode: None,
    }
}

/// Records one sample for `LUMEN_DIAG_PLAYBACK=1` and exits once complete.
/// Returns `true` when the caller should exit the render loop.
pub(crate) fn maybe_record_playback_diag(
    handle: &tauri::AppHandle,
    clock_pos: i64,
    frame_pts: i64,
    last_present_at: &mut Option<std::time::Instant>,
) -> bool {
    use std::sync::atomic::Ordering;
    let Some(pd) = crate::diag::playback_diag() else {
        return false;
    };
    if pd.started.elapsed() < pd.duration {
        let now = std::time::Instant::now();
        let interval_ms = last_present_at
            .map(|p| (now - p).as_secs_f64() * 1000.0)
            .unwrap_or(16.7);
        *last_present_at = Some(now);
        pd.samples
            .lock()
            .expect("playback samples lock")
            .push((clock_pos, frame_pts, interval_ms));
        return false;
    }
    if pd.reported.swap(true, Ordering::SeqCst) {
        return false;
    }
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
    true
}

pub(crate) fn emit_playhead_and_state(
    handle: &tauri::AppHandle,
    last_emit: &mut std::time::Instant,
    clock_pos: i64,
    is_paused: bool,
    dur_us: i64,
) {
    use tauri::Emitter as _;
    if last_emit.elapsed() < std::time::Duration::from_millis(100) {
        return;
    }
    *last_emit = std::time::Instant::now();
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

pub(crate) fn record_diag_interval() {
    use std::sync::atomic::Ordering;
    let Some(d) = crate::DIAG.get() else {
        return;
    };
    let idx = d.size_idx.load(Ordering::Relaxed);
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

pub(crate) fn extract_frame_input<'a>(
    cam_frame: Option<&'a lumen_media::DecodedFrame>,
    cam_matte: Option<&'a lumen_media::AlphaMatte>,
) -> (
    Option<lumen_render::Nv12Frame<'a>>,
    Option<lumen_render::AlphaMatteFrame<'a>>,
) {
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
    (camera_video, camera_matte)
}
