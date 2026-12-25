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

/// Evaluates the live camera layout, stage bounds, and reframed viewport crop
/// matching `playback_camera::resolve_live_viewport` so hit-testing aligns 1:1
/// with rendered pixels across 16:9, 9:16 `smart_crop`, `split_top`, and 1:1.
#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn resolve_active_framing(
    ir: &lumen_ir::ProjectIr,
    project_root: &std::path::Path,
    screen_id: &str,
    tl_us: i64,
    src_us: i64,
    video_aspect: f32,
) -> ActiveFraming {
    let eval_cam = lumen_ir::eval_camera(ir, lumen_ir::TimeUs(tl_us));
    let (camera_layout, has_camera) = match eval_cam {
        Some(c) if c.split_top => ("split_top", true),
        Some(c) if c.layout.size >= 0.999 && c.layout.margin <= 0.001 => ("fullscreen", true),
        Some(_) => ("pip_auto_avoid", true),
        None => ("hidden", false),
    };
    let cursor_track = std::fs::read(project_root.join(&ir.telemetry.input))
        .map(|b| lumen_ir::CursorTrack::parse_jsonl(&b))
        .unwrap_or_default();
    let stage = lumen_ir::resolve_stage_layout(&ir.canvas, video_aspect, camera_layout, has_camera);
    let viewport = lumen_ir::eval_reframe_viewport(
        ir,
        &cursor_track,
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
