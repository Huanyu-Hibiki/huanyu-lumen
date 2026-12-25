//! Tauri IPC commands for interactive canvas annotation creation, listing, and editing.

#[cfg(any(windows, target_os = "macos"))]
use lumen_ir::{AnnotationKind, MaterialKind, Payload, SegmentAnchor, TimeUs, TrackKind};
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
}

#[cfg(any(windows, target_os = "macos"))]
fn resolve_screen_context(
    ir: &lumen_ir::ProjectIr,
    playhead_us: i64,
) -> Result<ScreenContext, timeline_session::TimelineSessionError> {
    let (screen_id, mat) = ir
        .materials
        .iter()
        .find(|(_, m)| m.kind == MaterialKind::ScreenVideo)
        .ok_or_else(|| {
            timeline_session::TimelineSessionError::Rejected(
                "project has no screen_video material".into(),
            )
        })?;
    let screen_id = screen_id.clone();
    let mat_dur = mat.duration_us.0;
    let video_aspect = mat
        .width
        .zip(mat.height)
        .map(|(w, h)| w as f32 / h.max(1) as f32)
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
    Ok(ScreenContext {
        screen_id,
        mat_dur,
        tl_dur,
        tl_us,
        src_us,
        video_aspect,
    })
}

/// Maps `[tl_start, tl_end]` onto source time strictly within the visible
/// timeline; returns `Err` when either endpoint fails to project or the span collapses.
#[cfg(any(windows, target_os = "macos"))]
fn resolve_annotation_source_span(
    ir: &lumen_ir::ProjectIr,
    ctx: &ScreenContext,
) -> Result<(i64, i64), String> {
    let target_len = 3_000_000_i64.min(ctx.tl_dur);
    let tl_start = (ctx.tl_us - 1_000_000).clamp(0, (ctx.tl_dur - target_len).max(0));
    let tl_end = (tl_start + target_len).min(ctx.tl_dur);
    let src_start = lumen_ir::project_timeline_to_source(ir, &ctx.screen_id, TimeUs(tl_start))
        .ok_or_else(|| "annotation start falls outside main_video timeline".to_string())?
        .0;
    let src_end = lumen_ir::project_timeline_to_source(ir, &ctx.screen_id, TimeUs(tl_end))
        .ok_or_else(|| "annotation end falls outside main_video timeline".to_string())?
        .0;
    let clamped_start = src_start.clamp(0, ctx.mat_dur.saturating_sub(1));
    let clamped_end = src_end.clamp(0, ctx.mat_dur);
    if clamped_end <= clamped_start {
        return Err("annotation range collapsed across timeline cut".into());
    }
    Ok((clamped_start, clamped_end))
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
    let paths = {
        let guard = state.timeline.lock().map_err(|e| e.to_string())?;
        guard
            .as_ref()
            .map(crate::preview_layout::session_framing_paths)
    };
    let framing_inputs = paths
        .as_ref()
        .map(|(cur, cam)| crate::preview_layout::load_framing_inputs(Some(cur), cam.as_deref()))
        .unwrap_or_else(|| crate::preview_layout::load_framing_inputs(None, None));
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
    let (src_start, safe_end) = resolve_annotation_source_span(ir, &ctx)?;
    let framing = crate::preview_layout::resolve_active_framing(
        ir,
        &framing_inputs,
        &ctx.screen_id,
        ctx.tl_us,
        ctx.src_us,
        ctx.video_aspect,
    );
    let mapped = crate::preview_layout::slot_rect_to_source_uv(
        &ir.canvas,
        ctx.video_aspect,
        framing.camera_layout,
        framing.has_camera,
        framing.viewport,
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
    let paths = {
        let guard = state.timeline.lock().map_err(|e| e.to_string())?;
        let Some(session) = guard.as_ref() else {
            return Ok(Vec::new());
        };
        let has_anns = session
            .session_ir()
            .track(TrackKind::Annotation)
            .is_some_and(|t| !t.segments.is_empty());
        if !has_anns {
            return Ok(Vec::new());
        }
        crate::preview_layout::session_framing_paths(session)
    };
    let framing_inputs =
        crate::preview_layout::load_framing_inputs(Some(&paths.0), paths.1.as_deref());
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
    if track.segments.is_empty() {
        return Ok(Vec::new());
    }
    let framing = crate::preview_layout::resolve_active_framing(
        ir,
        &framing_inputs,
        &ctx.screen_id,
        ctx.tl_us,
        ctx.src_us,
        ctx.video_aspect,
    );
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
            framing.camera_layout,
            framing.has_camera,
            framing.viewport,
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
    let framing_inputs = if rect.is_some() {
        let paths = {
            let guard = state.timeline.lock().map_err(|e| e.to_string())?;
            guard
                .as_ref()
                .map(crate::preview_layout::session_framing_paths)
        };
        paths.map(|(cur, cam)| {
            crate::preview_layout::load_framing_inputs(Some(&cur), cam.as_deref())
        })
    } else {
        None
    };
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
        let fallback;
        let inputs = match framing_inputs.as_ref() {
            Some(f) => f,
            None => {
                fallback = crate::preview_layout::load_framing_inputs(None, None);
                &fallback
            }
        };
        let framing = crate::preview_layout::resolve_active_framing(
            ir,
            inputs,
            &ctx.screen_id,
            ctx.tl_us,
            ctx.src_us,
            ctx.video_aspect,
        );
        Some(crate::preview_layout::slot_rect_to_source_uv(
            &ir.canvas,
            ctx.video_aspect,
            framing.camera_layout,
            framing.has_camera,
            framing.viewport,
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

#[cfg(all(test, any(windows, target_os = "macos")))]
#[path = "annotation_cmds_tests.rs"]
mod tests;
