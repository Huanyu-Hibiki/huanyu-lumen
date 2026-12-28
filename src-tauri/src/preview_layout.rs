//! Preview stage geometry (slice ④): the single source of truth for
//! letterboxing the 16:9 stage hole and mapping the React-measured slot to
//! physical pixels. The frontend only measures and reports; every sizing
//! decision lives here so golden tests can pin it.

/// Letterboxes the largest `aspect` rectangle into the stage, insetting each
/// axis by `margin` (px, once per axis) and clamping to `min_w`/`min_h`.
/// Both results are floored: the slot div must never be a sub-pixel size.
pub fn fit_stage(
    stage_w: f64,
    stage_h: f64,
    aspect: f64,
    margin: f64,
    min_w: f64,
    min_h: f64,
) -> (f64, f64) {
    let avail_w = (stage_w - margin).max(0.0);
    let avail_h = (stage_h - margin).max(0.0);
    let w = avail_w.min(avail_h * aspect).max(min_w);
    let h = (w / aspect).max(min_h);
    (w.floor(), h.floor())
}

/// Resolved active camera layout state and viewport crop for preview hit-testing.
#[cfg(any(windows, target_os = "macos"))]
pub(crate) struct ActiveFraming {
    pub(crate) camera_layout: &'static str,
    pub(crate) has_camera: bool,
    pub(crate) viewport: lumen_ir::ViewportCrop,
}

/// Cached `CursorTrack` and camera-file existence inputs collected outside
/// `state.timeline.lock()` so hot-path IPC avoids disk I/O under the mutex.
#[cfg(any(windows, target_os = "macos"))]
pub(crate) struct FramingInputs {
    pub(crate) cursor_track: std::sync::Arc<lumen_ir::CursorTrack>,
    pub(crate) has_camera_file: bool,
}

#[cfg(any(windows, target_os = "macos"))]
type CursorCacheKey = (std::path::PathBuf, u64, Option<std::time::SystemTime>);

#[cfg(any(windows, target_os = "macos"))]
#[derive(Default)]
struct CursorTrackCache {
    key: Option<CursorCacheKey>,
    track: std::sync::Arc<lumen_ir::CursorTrack>,
}

#[cfg(any(windows, target_os = "macos"))]
fn load_cursor_track_with_cache(
    cache: &std::sync::Mutex<CursorTrackCache>,
    path: &std::path::Path,
) -> std::sync::Arc<lumen_ir::CursorTrack> {
    use std::sync::Arc;
    let Some(meta) = std::fs::metadata(path).ok() else {
        return Arc::new(lumen_ir::CursorTrack::default());
    };
    let key = (path.to_path_buf(), meta.len(), meta.modified().ok());
    if let Ok(guard) = cache.lock() {
        if guard.key.as_ref() == Some(&key) {
            return Arc::clone(&guard.track);
        }
    }
    let track = Arc::new(
        std::fs::read(path)
            .map(|b| lumen_ir::CursorTrack::parse_jsonl(&b))
            .unwrap_or_default(),
    );
    if let Ok(mut guard) = cache.lock() {
        guard.key = Some(key);
        guard.track = Arc::clone(&track);
    }
    track
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn load_cursor_track_cached(
    path: &std::path::Path,
) -> std::sync::Arc<lumen_ir::CursorTrack> {
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<CursorTrackCache>> = OnceLock::new();
    load_cursor_track_with_cache(
        CACHE.get_or_init(|| Mutex::new(CursorTrackCache::default())),
        path,
    )
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn session_framing_paths(
    session: &crate::timeline_session::TimelineSession,
) -> (std::path::PathBuf, Option<std::path::PathBuf>) {
    let ir = session.session_ir();
    let root = session.root();
    let cursor_path = root.join(&ir.telemetry.input);
    let cam_path = ir
        .materials
        .values()
        .find(|m| m.kind == lumen_ir::MaterialKind::CameraVideo)
        .map(|m| root.join(&m.rel_path));
    (cursor_path, cam_path)
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn load_framing_inputs(
    cursor_path: Option<&std::path::Path>,
    cam_path: Option<&std::path::Path>,
) -> FramingInputs {
    FramingInputs {
        cursor_track: cursor_path
            .map(load_cursor_track_cached)
            .unwrap_or_default(),
        has_camera_file: cam_path.is_some_and(|p| p.is_file()),
    }
}

/// Evaluates the live camera layout, stage bounds, and reframed viewport crop
/// matching `LiveCameraState::resolve_live_viewport` so hit-testing aligns 1:1
/// with rendered pixels across 16:9, 9:16 `smart_crop`, `split_top`, and 1:1.
#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn resolve_active_framing(
    ir: &lumen_ir::ProjectIr,
    inputs: &FramingInputs,
    screen_id: &str,
    tl_us: i64,
    src_us: i64,
    video_aspect: f32,
) -> ActiveFraming {
    let eval_cam = crate::playback_camera::effective_camera(
        lumen_ir::eval_camera(ir, lumen_ir::TimeUs(tl_us)),
        inputs.has_camera_file,
    );
    let (camera_layout, has_camera) = match eval_cam {
        Some(c) => (c.stage_layout_key(), true),
        None => ("hidden", false),
    };
    let stage = lumen_ir::resolve_stage_layout(&ir.canvas, video_aspect, camera_layout, has_camera);
    let viewport = lumen_ir::eval_reframe_viewport(
        ir,
        &inputs.cursor_track,
        screen_id,
        lumen_ir::TimeUs(src_us),
        video_aspect,
        &stage,
    );
    ActiveFraming {
        camera_layout,
        has_camera,
        viewport,
    }
}

/// Converts a drag rect reported in raw `PreviewSlot` UV coords (`0..=1`) into
/// source-video UV coords through the unified stage layout and reframed viewport.
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
pub(crate) fn slot_rect_to_source_uv(
    canvas: &lumen_ir::Canvas,
    video_aspect: f32,
    camera_layout: &str,
    has_camera: bool,
    viewport: lumen_ir::ViewportCrop,
    rect: [f32; 4],
    is_arrow: bool,
) -> [f32; 4] {
    let stage = lumen_ir::resolve_stage_layout(canvas, video_aspect, camera_layout, has_camera);
    let origin_x = stage.card_origin_uv[0];
    let origin_y = stage.card_origin_uv[1];
    let size_w = stage.card_size_uv[0].max(1e-4);
    let size_h = stage.card_size_uv[1].max(1e-4);
    let map_pt = |u: f32, v: f32| -> (f32, f32) {
        let cu = (u - origin_x) / size_w;
        let cv = (v - origin_y) / size_h;
        let (su, sv) = viewport.card_uv_to_source_uv(cu, cv);
        (su.clamp(0.0, 1.0), sv.clamp(0.0, 1.0))
    };
    if is_arrow {
        let (x0, y0) = map_pt(rect[0], rect[1]);
        let (x1, y1) = map_pt(rect[2], rect[3]);
        [x0, y0, x1, y1]
    } else {
        let (x0, y0) = map_pt(rect[0], rect[1]);
        let (x1, y1) = map_pt(rect[0] + rect[2], rect[1] + rect[3]);
        let rw = (x1 - x0).max(0.01).min(1.0 - x0);
        let rh = (y1 - y0).max(0.01).min(1.0 - y0);
        [x0, y0, rw, rh]
    }
}

/// Exact inverse of [`slot_rect_to_source_uv`]: projects a source-video UV
/// annotation rect into raw `PreviewSlot` UV coords (`0..=1`) under `viewport`.
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
pub(crate) fn source_uv_to_slot_rect(
    canvas: &lumen_ir::Canvas,
    video_aspect: f32,
    camera_layout: &str,
    has_camera: bool,
    viewport: lumen_ir::ViewportCrop,
    rect: [f32; 4],
    is_arrow: bool,
) -> [f32; 4] {
    let stage = lumen_ir::resolve_stage_layout(canvas, video_aspect, camera_layout, has_camera);
    let origin_x = stage.card_origin_uv[0];
    let origin_y = stage.card_origin_uv[1];
    let size_w = stage.card_size_uv[0].max(1e-4);
    let size_h = stage.card_size_uv[1].max(1e-4);
    let map_pt = |su: f32, sv: f32| -> (f32, f32) {
        let (cu, cv) = viewport.source_uv_to_card_uv(su, sv);
        (origin_x + cu * size_w, origin_y + cv * size_h)
    };
    if is_arrow {
        let (x0, y0) = map_pt(rect[0], rect[1]);
        let (x1, y1) = map_pt(rect[2], rect[3]);
        [x0, y0, x1, y1]
    } else {
        let (x0, y0) = map_pt(rect[0], rect[1]);
        let (x1, y1) = map_pt(rect[0] + rect[2], rect[1] + rect[3]);
        [x0, y0, (x1 - x0).max(0.005), (y1 - y0).max(0.005)]
    }
}

#[cfg(test)]
#[path = "preview_layout_tests.rs"]
mod tests;

#[cfg(all(test, any(windows, target_os = "macos")))]
#[path = "preview_layout_framing_tests.rs"]
mod framing_tests;
