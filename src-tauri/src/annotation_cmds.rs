//! Tauri IPC commands for interactive canvas annotation creation, listing, and editing.

#[cfg(any(windows, target_os = "macos"))]
use lumen_ir::{
    AnnotationKind, EvaluatedZoom, MaterialKind, Payload, SegmentAnchor, TimeUs, TrackKind,
};
#[cfg(any(windows, target_os = "macos"))]
use serde::Serialize;

#[cfg(any(windows, target_os = "macos"))]
use crate::{AppState, timeline_session};

#[cfg(any(windows, target_os = "macos"))]
#[derive(Debug, Clone, Serialize)]
pub(crate) struct ActiveAnnotationView {
    id: String,
    kind: String,
    slot_rect: [f32; 4],
    color: String,
    strength: f32,
    source_start_us: i64,
    source_end_us: i64,
}

#[cfg(any(windows, target_os = "macos"))]
fn kind_to_str(kind: AnnotationKind) -> &'static str {
    match kind {
        AnnotationKind::Blur => "blur",
        AnnotationKind::Mosaic => "mosaic",
        AnnotationKind::Highlight => "highlight",
        AnnotationKind::Arrow => "arrow",
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn parse_kind(kind: &str) -> Result<AnnotationKind, String> {
    match kind {
        "blur" => Ok(AnnotationKind::Blur),
        "mosaic" => Ok(AnnotationKind::Mosaic),
        "highlight" => Ok(AnnotationKind::Highlight),
        "arrow" => Ok(AnnotationKind::Arrow),
        other => Err(format!("unknown annotation kind: {other}")),
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn current_playhead_us(state: &AppState, override_us: Option<i64>) -> Result<i64, String> {
    if let Some(t) = override_us {
        return Ok(t.max(0));
    }
    Ok(state
        .playback
        .lock()
        .map_err(|e| e.to_string())?
        .as_ref()
        .map_or(0_i64, |s| s.position_us().max(0)))
}

#[cfg(any(windows, target_os = "macos"))]
struct ScreenContext {
    screen_id: String,
    mat_dur: i64,
    tl_dur: i64,
    tl_us: i64,
    src_us: i64,
    video_aspect: f32,
    zoom: EvaluatedZoom,
}

#[cfg(any(windows, target_os = "macos"))]
fn resolve_screen_context(
    ir: &lumen_ir::ProjectIr,
    playhead_us: i64,
) -> Result<ScreenContext, timeline_session::TimelineSessionError> {
    let screen_mat = ir
        .materials
        .iter()
        .find(|(_, m)| m.kind == MaterialKind::ScreenVideo);
    let screen_id = screen_mat
        .map(|(id, _)| id.clone())
        .unwrap_or_else(|| "m_screen".into());
    let mat_dur = screen_mat.map_or(30_000_000, |(_, m)| m.duration_us.0);
    let video_aspect = screen_mat
        .and_then(|(_, m)| Some(m.width? as f32 / m.height?.max(1) as f32))
        .unwrap_or(16.0 / 9.0);
    let tl_dur = lumen_ir::timeline_duration(ir).0.max(1);
    let tl_us = playhead_us.clamp(0, tl_dur);
    let src_us = lumen_ir::project_timeline_to_source(ir, &screen_id, TimeUs(tl_us))
        .ok_or_else(|| {
            timeline_session::TimelineSessionError::Rejected(
                "playhead outside main_video timeline".into(),
            )
        })?
        .0;
    let zoom = lumen_ir::eval_zoom(ir, &screen_id, TimeUs(src_us));
    Ok(ScreenContext {
        screen_id,
        mat_dur,
        tl_dur,
        tl_us,
        src_us,
        video_aspect,
        zoom,
    })
}

/// Projects the playhead into `Source Time`, creates a Tier 2 annotation anchored
/// strictly in `Source Time`, and returns `{ segment_id, state }` so the frontend
/// can immediately select and edit the newly created annotation.
#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn timeline_add_annotation(
    state: tauri::State<'_, AppState>,
    kind: String,
    rect: [f32; 4],
    color: Option<String>,
    strength: Option<f32>,
) -> Result<serde_json::Value, String> {
    let ann_kind = parse_kind(&kind)?;
    let playhead = state
        .playback
        .lock()
        .map_err(|e| e.to_string())?
        .as_ref()
        .map_or(-1_i64, |s| s.position_us());
    let color = color.unwrap_or_else(|| "#f59e0b".into());
    let strength = strength.unwrap_or(0.65);
    let mut guard = state.timeline.lock().map_err(|e| e.to_string())?;
    let session = guard
        .as_mut()
        .ok_or_else(|| "timeline session unavailable".to_string())?;
    let ir = session.session_ir();
    let fallback_center = (lumen_ir::timeline_duration(ir).0.max(1) / 2).min(3_000_000);
    let center = if playhead >= 0 {
        playhead
    } else {
        fallback_center
    };
    let ctx = resolve_screen_context(ir, center).map_err(|e| e.to_string())?;
    let tl_start = (ctx.tl_us - 1_000_000).clamp(0, (ctx.tl_dur - 3_000_000).max(0));
    let tl_end = (tl_start + 3_000_000).min(ctx.tl_dur);
    let src_start = lumen_ir::project_timeline_to_source(ir, &ctx.screen_id, TimeUs(tl_start))
        .map_or(ctx.src_us, |t| t.0);
    let src_end = lumen_ir::project_timeline_to_source(ir, &ctx.screen_id, TimeUs(tl_end))
        .map(|t| t.0)
        .filter(|&end| end > src_start)
        .unwrap_or_else(|| (src_start + 3_000_000).min(ctx.mat_dur));
    let safe_end = src_end.max((src_start + 1).min(ctx.mat_dur));
    let mapped = crate::preview_layout::slot_rect_to_source_uv(
        &ir.canvas,
        ctx.video_aspect,
        ctx.zoom,
        rect,
        ann_kind == AnnotationKind::Arrow,
    );
    let (segment_id, new_state) = session
        .add_annotation_returning_id(src_start, safe_end, ann_kind, mapped, &color, strength)
        .map_err(|e| e.to_string())?;
    Ok(serde_json::json!({
        "segment_id": segment_id,
        "state": new_state,
    }))
}

/// Lists all annotation segments active at the playhead (or `t_us`) projected
/// into `PreviewSlot` UV coords through the active camera zoom.
#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn timeline_active_annotations(
    state: tauri::State<'_, AppState>,
    t_us: Option<i64>,
) -> Result<Vec<ActiveAnnotationView>, String> {
    let playhead = current_playhead_us(&state, t_us)?;
    let guard = state.timeline.lock().map_err(|e| e.to_string())?;
    let Some(session) = guard.as_ref() else {
        return Ok(Vec::new());
    };
    let ir = session.session_ir();
    let Ok(ctx) = resolve_screen_context(ir, playhead) else {
        return Ok(Vec::new());
    };
    let Some(track) = ir.track(TrackKind::Annotation) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for seg in &track.segments {
        let (
            SegmentAnchor::Derived { anchor },
            Payload::Annotation {
                kind,
                rect,
                color,
                strength,
            },
        ) = (&seg.anchor, &seg.payload)
        else {
            continue;
        };
        if anchor.material_id != ctx.screen_id
            || ctx.src_us < anchor.source[0].0
            || ctx.src_us > anchor.source[1].0
        {
            continue;
        }
        let slot_rect = crate::preview_layout::source_uv_to_slot_rect(
            &ir.canvas,
            ctx.video_aspect,
            ctx.zoom,
            *rect,
            *kind == AnnotationKind::Arrow,
        );
        out.push(ActiveAnnotationView {
            id: seg.id.clone(),
            kind: kind_to_str(*kind).into(),
            slot_rect,
            color: color.clone(),
            strength: *strength,
            source_start_us: anchor.source[0].0,
            source_end_us: anchor.source[1].0,
        });
    }
    Ok(out)
}

/// Updates an existing annotation's geometry, color, and/or strength as a single
/// undoable `UpsertAnnotation` edit. Passing `rect: None` avoids coordinate drift.
#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn timeline_update_annotation(
    state: tauri::State<'_, AppState>,
    segment_id: String,
    rect: Option<[f32; 4]>,
    color: Option<String>,
    strength: Option<f32>,
    t_us: Option<i64>,
) -> Result<serde_json::Value, String> {
    let playhead = current_playhead_us(&state, t_us)?;
    let mut guard = state.timeline.lock().map_err(|e| e.to_string())?;
    let session = guard
        .as_mut()
        .ok_or_else(|| "timeline session unavailable".to_string())?;
    let mapped_rect = if let Some(slot_rect) = rect {
        let ir = session.session_ir();
        let is_arrow = ir
            .track(TrackKind::Annotation)
            .and_then(|t| t.segments.iter().find(|s| s.id == segment_id))
            .map(|s| {
                matches!(
                    s.payload,
                    Payload::Annotation {
                        kind: AnnotationKind::Arrow,
                        ..
                    }
                )
            })
            .ok_or_else(|| format!("unknown annotation segment: {segment_id}"))?;
        let ctx = resolve_screen_context(ir, playhead).map_err(|e| e.to_string())?;
        Some(crate::preview_layout::slot_rect_to_source_uv(
            &ir.canvas,
            ctx.video_aspect,
            ctx.zoom,
            slot_rect,
            is_arrow,
        ))
    } else {
        None
    };
    let new_state = session
        .update_annotation(&segment_id, mapped_rect, color.as_deref(), strength)
        .map_err(|e| e.to_string())?;
    serde_json::to_value(new_state).map_err(|e| e.to_string())
}
