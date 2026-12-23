//! Cross-platform local ASR service coordinating `ModelStore`, `P2AsrWorker`,
//! and `.lumenproj` manifest persistence (ADR-0004: zero LLM BYOK).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use lumen_asr::{
    AsrEngine, AsrError, AsrJobStatus, CancelToken, LanguageHint, ModelStatus, ModelStore,
    P2AsrWorker, SystemCurlDownloader, transcript_to_subtitle_segments,
};
use lumen_ir::{DirProjectStore, MaterialKind, ProjectIr, ProjectPackage};
use serde::Serialize;

use crate::timeline_session::{TimelineSession, TimelineState};

/// Model download state exposed to the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadState {
    Idle,
    Downloading,
    Failed,
}

/// Snapshot of the active or most recent model download.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DownloadSnapshot {
    pub state: DownloadState,
    pub model_id: Option<String>,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub error: Option<String>,
}

impl Default for DownloadSnapshot {
    fn default() -> Self {
        Self {
            state: DownloadState::Idle,
            model_id: None,
            downloaded_bytes: 0,
            total_bytes: None,
            error: None,
        }
    }
}

/// Combined status snapshot for local ASR backend, models, job, and download.
#[derive(Debug, Clone, Serialize)]
pub struct AsrOverview {
    pub backend: String,
    pub engine_available: bool,
    pub models_dir: String,
    pub models: Vec<ModelStatus>,
    pub job: AsrJobStatus,
    pub download: DownloadSnapshot,
}

/// Outcome of polling the background ASR job and applying completed results to the timeline.
#[derive(Debug, Serialize)]
pub struct AsrPollResult {
    pub job: AsrJobStatus,
    pub applied: bool,
    pub timeline_state: Option<TimelineState>,
}

/// Owns the local Whisper model store and preemptible P2 transcription worker.
pub struct AsrService {
    model_store: ModelStore,
    lazy_engine: bool,
    engine: OnceLock<Arc<dyn AsrEngine>>,
    worker: OnceLock<P2AsrWorker>,
    applied_job_id: Mutex<Option<u64>>,
    submitted_root: Mutex<Option<(u64, PathBuf)>>,
    download: Arc<Mutex<DownloadSnapshot>>,
    download_cancel: Mutex<Option<CancelToken>>,
    download_gen: Arc<AtomicU64>,
}

impl AsrService {
    pub fn new(model_store: ModelStore, engine: Arc<dyn AsrEngine>) -> Self {
        let worker = P2AsrWorker::new(Arc::clone(&engine));
        let engine_cell = OnceLock::new();
        let _ = engine_cell.set(engine);
        let worker_cell = OnceLock::new();
        let _ = worker_cell.set(worker);
        Self {
            model_store,
            lazy_engine: false,
            engine: engine_cell,
            worker: worker_cell,
            applied_job_id: Mutex::new(None),
            submitted_root: Mutex::new(None),
            download: Arc::new(Mutex::new(DownloadSnapshot::default())),
            download_cancel: Mutex::new(None),
            download_gen: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Defers `whisper-cli` PATH scanning until first ASR command so desktop
    /// cold start stays fast.
    pub fn default_runtime() -> Self {
        Self {
            model_store: ModelStore::new(ModelStore::default_models_dir()),
            lazy_engine: true,
            engine: OnceLock::new(),
            worker: OnceLock::new(),
            applied_job_id: Mutex::new(None),
            submitted_root: Mutex::new(None),
            download: Arc::new(Mutex::new(DownloadSnapshot::default())),
            download_cancel: Mutex::new(None),
            download_gen: Arc::new(AtomicU64::new(0)),
        }
    }

    fn resolve_engine(&self) -> &Arc<dyn AsrEngine> {
        self.engine.get_or_init(|| {
            if self.lazy_engine && std::env::var("LUMEN_ASR_MOCK").ok().as_deref() == Some("1") {
                Arc::new(lumen_asr::MockAsrEngine::from_vad_bilingual())
            } else {
                lumen_asr::detect_best_engine()
            }
        })
    }

    fn resolve_worker(&self) -> &P2AsrWorker {
        self.worker
            .get_or_init(|| P2AsrWorker::new(Arc::clone(self.resolve_engine())))
    }

    pub fn overview(&self) -> AsrOverview {
        let engine = self.resolve_engine();
        let worker = self.resolve_worker();
        let download = self.download.lock().map(|d| d.clone()).unwrap_or_default();
        AsrOverview {
            backend: engine.backend_id().to_owned(),
            engine_available: engine.is_available(),
            models_dir: self.model_store.dir().display().to_string(),
            models: self.model_store.list_statuses(),
            job: worker.status(),
            download,
        }
    }

    pub fn import_model_offline(
        &self,
        model_id: &str,
        source_path: &Path,
    ) -> Result<ModelStatus, String> {
        self.model_store
            .import_offline(model_id, source_path)
            .map_err(|e| e.to_string())?;
        self.model_store
            .list_statuses()
            .into_iter()
            .find(|m| m.id == model_id)
            .ok_or_else(|| format!("unknown model id: {model_id}"))
    }

    pub fn start_model_download(&self, model_id: &str) -> Result<(), String> {
        let meta = self
            .model_store
            .list_statuses()
            .into_iter()
            .find(|m| m.id == model_id)
            .ok_or_else(|| format!("unknown model id: {model_id}"))?;
        let mut dl = self.download.lock().map_err(|e| e.to_string())?;
        if dl.state == DownloadState::Downloading {
            return Err("another model download is already running".into());
        }
        let cancel = CancelToken::new();
        *dl = DownloadSnapshot {
            state: DownloadState::Downloading,
            model_id: Some(model_id.to_owned()),
            downloaded_bytes: 0,
            total_bytes: Some(meta.size_bytes),
            error: None,
        };
        drop(dl);
        *self.download_cancel.lock().map_err(|e| e.to_string())? = Some(cancel.clone());

        let my_gen = self.download_gen.fetch_add(1, Ordering::AcqRel) + 1;
        let dl_gen = Arc::clone(&self.download_gen);
        let store = self.model_store.clone();
        let dl_state = Arc::clone(&self.download);
        let id = model_id.to_owned();
        std::thread::spawn(move || {
            let result = store.download(&id, &SystemCurlDownloader, &cancel, &mut |progress| {
                if dl_gen.load(Ordering::Acquire) != my_gen {
                    return;
                }
                if let Ok(mut snap) = dl_state.lock() {
                    snap.downloaded_bytes = progress.downloaded_bytes;
                    snap.total_bytes = progress.total_bytes;
                }
            });
            if dl_gen.load(Ordering::Acquire) != my_gen {
                return;
            }
            if let Ok(mut snap) = dl_state.lock() {
                match result {
                    Ok(_) | Err(AsrError::Cancelled) => *snap = DownloadSnapshot::default(),
                    Err(err) => {
                        snap.state = DownloadState::Failed;
                        snap.error = Some(err.to_string());
                    }
                }
            }
        });
        Ok(())
    }

    pub fn cancel_model_download(&self) {
        if let Ok(guard) = self.download_cancel.lock()
            && let Some(cancel) = guard.as_ref()
        {
            cancel.cancel();
        }
    }

    pub fn remove_model(&self, model_id: &str) -> Result<(), String> {
        let dl = self.download.lock().map_err(|e| e.to_string())?;
        if dl.state == DownloadState::Downloading && dl.model_id.as_deref() == Some(model_id) {
            return Err("cannot remove model while a download is active".into());
        }
        drop(dl);
        self.model_store.remove(model_id).map_err(|e| e.to_string())
    }

    pub fn start_transcription(
        &self,
        project_root: &Path,
        ir: &ProjectIr,
        model_id: &str,
        language: LanguageHint,
    ) -> Result<u64, String> {
        let (_, mic) = ir
            .materials
            .iter()
            .find(|(_, m)| m.kind == MaterialKind::MicAudio)
            .ok_or_else(|| "project has no mic_audio material".to_owned())?;
        let wav_path = project_root.join(&mic.rel_path);
        let engine = self.resolve_engine();
        let model_path = if engine.backend_id() == "mock" {
            None
        } else {
            if !engine.is_available() {
                return Err(format!(
                    "ASR engine `{}` unavailable: install whisper-cli or set LUMEN_WHISPER_CLI",
                    engine.backend_id()
                ));
            }
            Some(
                self.model_store
                    .resolve_verified(model_id)
                    .map_err(|e| e.to_string())?,
            )
        };
        let job_id = self.resolve_worker().submit_wav_file(
            wav_path,
            model_id.to_owned(),
            model_path,
            language,
            None,
        );
        *self.submitted_root.lock().map_err(|e| e.to_string())? =
            Some((job_id, project_root.to_path_buf()));
        Ok(job_id)
    }

    pub fn cancel_transcription(&self) {
        if let Some(worker) = self.worker.get() {
            worker.cancel();
        }
    }

    pub fn poll_and_apply(
        &self,
        project_root: &Path,
        timeline: &mut TimelineSession,
    ) -> Result<AsrPollResult, String> {
        let Some(worker) = self.worker.get() else {
            return Ok(AsrPollResult {
                job: AsrJobStatus::Idle,
                applied: false,
                timeline_state: None,
            });
        };
        let job = worker.status();
        let AsrJobStatus::Completed {
            job_id,
            ref document,
        } = job
        else {
            return Ok(AsrPollResult {
                job,
                applied: false,
                timeline_state: None,
            });
        };

        let mut applied = self.applied_job_id.lock().map_err(|e| e.to_string())?;
        if *applied == Some(job_id) {
            return Ok(AsrPollResult {
                job,
                applied: false,
                timeline_state: None,
            });
        }
        let owner_matches = self
            .submitted_root
            .lock()
            .map_err(|e| e.to_string())?
            .as_ref()
            .is_some_and(|(id, root)| *id == job_id && root == project_root);
        if !owner_matches {
            *applied = Some(job_id);
            return Ok(AsrPollResult {
                job,
                applied: false,
                timeline_state: None,
            });
        }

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
        let state = timeline
            .apply_transcript(
                document.engine.clone(),
                document.model.clone(),
                segments,
                Some(new_ctx_fp),
            )
            .map_err(|e| e.to_string())?;
        *applied = Some(job_id);
        Ok(AsrPollResult {
            job,
            applied: true,
            timeline_state: Some(state),
        })
    }

    pub fn wait_idle(&self) -> AsrJobStatus {
        self.worker
            .get()
            .map_or(AsrJobStatus::Idle, P2AsrWorker::wait_idle)
    }
}
