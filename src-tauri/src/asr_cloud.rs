//! Helper resolving optional Cloud ASR providers and persisting completed transcripts.

use std::path::Path;
use std::sync::Arc;

use lumen_asr::{
    ALIYUN_DEFAULT_BASE_URL, ALIYUN_DEFAULT_MODEL, AliyunAsrEngine, AliyunConfig, AsrEngine,
    TranscriptDocument, VOLC_DEFAULT_ENDPOINT, VOLC_DEFAULT_RESOURCE_ID, VolcengineAsrEngine,
    VolcengineConfig, transcript_to_subtitle_segments,
};
use lumen_ir::{DirProjectStore, MaterialKind, ProjectPackage};

use crate::settings::AppSettings;
use crate::timeline_session::{TimelineSession, TimelineState};

/// Returns `Some((provider_id, configured))` when a cloud ASR provider is active.
pub fn cloud_provider_status(settings: &AppSettings) -> Option<(&'static str, bool)> {
    match settings.asr_provider.as_str() {
        "volcengine" => Some((
            "volcengine",
            !settings.volc_app_id.trim().is_empty()
                && !settings.volc_access_token.trim().is_empty(),
        )),
        "aliyun" => Some(("aliyun", !settings.aliyun_api_key.trim().is_empty())),
        _ => None,
    }
}

/// Builds a Cloud [`AsrEngine`] for the selected provider, or returns `None` for local Whisper.
pub fn resolve_cloud_engine(settings: &AppSettings) -> Option<Result<Arc<dyn AsrEngine>, String>> {
    match settings.asr_provider.as_str() {
        "volcengine" => {
            let cfg = VolcengineConfig {
                app_id: settings.volc_app_id.trim().to_owned(),
                access_token: settings.volc_access_token.trim().to_owned(),
                resource_id: if settings.volc_resource_id.trim().is_empty() {
                    VOLC_DEFAULT_RESOURCE_ID.to_owned()
                } else {
                    settings.volc_resource_id.trim().to_owned()
                },
                endpoint: VOLC_DEFAULT_ENDPOINT.to_owned(),
            };
            if !cfg.is_configured() {
                return Some(Err(
                    "Volcengine ASR credentials missing: set App ID and Access Token in Settings"
                        .into(),
                ));
            }
            Some(Ok(Arc::new(VolcengineAsrEngine::new(cfg))))
        }
        "aliyun" => {
            let cfg = AliyunConfig {
                api_key: settings.aliyun_api_key.trim().to_owned(),
                model: if settings.aliyun_model.trim().is_empty() {
                    ALIYUN_DEFAULT_MODEL.to_owned()
                } else {
                    settings.aliyun_model.trim().to_owned()
                },
                base_url: if settings.aliyun_base_url.trim().is_empty() {
                    ALIYUN_DEFAULT_BASE_URL.to_owned()
                } else {
                    settings.aliyun_base_url.trim().to_owned()
                },
            };
            if !cfg.is_configured() {
                return Some(Err(
                    "Aliyun Bailian ASR API Key missing: configure it in Settings".into(),
                ));
            }
            if let Err(e) = lumen_asr::cloud_http::validate_aliyun_base_url(&cfg.base_url) {
                return Some(Err(e.to_string()));
            }
            Some(Ok(Arc::new(AliyunAsrEngine::new(cfg))))
        }
        _ => None,
    }
}

/// Persists a completed transcript to `.lumenproj`, calibrates against screen
/// telemetry vocabulary when present, and applies it to the live timeline.
pub(crate) fn persist_and_apply_transcript(
    project_root: &Path,
    timeline: &mut TimelineSession,
    document: &TranscriptDocument,
) -> Result<TimelineState, String> {
    let ir = timeline.ir_snapshot();
    let mic_id = ir
        .materials
        .iter()
        .find(|(_, m)| m.kind == MaterialKind::MicAudio)
        .map(|(id, _)| id.clone())
        .unwrap_or_else(|| "m_mic".to_owned());
    let rel_path = ir.transcript.rel_path.clone();
    let bytes = serde_json::to_vec_pretty(document).map_err(|e| e.to_string())?;
    let mut store = DirProjectStore::open(project_root);
    let new_ctx_fp = ProjectPackage::persist_transcript(&mut store, &rel_path, &bytes)
        .map_err(|e| e.to_string())?;
    let raw_segments = transcript_to_subtitle_segments(document, &mic_id);
    let semantic_path = project_root.join(&ir.telemetry.semantic);
    let segments = match std::fs::read(&semantic_path) {
        Ok(sem_bytes) => {
            let vocab = lumen_ir::parse_semantic_vocabulary(&sem_bytes);
            lumen_ir::calibrate_subtitles(&raw_segments, &vocab).segments
        }
        Err(_) => raw_segments,
    };
    timeline
        .apply_transcript(
            document.engine.clone(),
            document.model.clone(),
            segments,
            Some(new_ctx_fp),
        )
        .map_err(|e| e.to_string())
}

/// Persists a completed transcript to its original `.lumenproj` on disk when
/// the user switched projects before polling the completed job (never drops
/// already-paid cloud transcriptions).
pub(crate) fn persist_transcript_to_package(
    orig_root: &Path,
    document: &TranscriptDocument,
) -> Result<(), String> {
    if !orig_root.join("project.json").is_file() {
        return Ok(());
    }
    let mut session =
        TimelineSession::open_package_persisting(orig_root).map_err(|e| e.to_string())?;
    let _ = persist_and_apply_transcript(orig_root, &mut session, document)?;
    Ok(())
}
