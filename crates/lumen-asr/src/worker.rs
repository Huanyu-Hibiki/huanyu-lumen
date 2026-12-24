use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use crate::audio::{Pcm16k, parse_wav_mono, resample_to_16k};
use crate::engine::{AsrEngine, AsrRequest, LanguageHint};
use crate::error::AsrError;
use crate::models::CancelToken;
use crate::schema::{TranscriptDocument, validate_transcript};

/// Processing stage reported by [`P2AsrWorker`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AsrStage {
    LoadingAudio,
    Resampling,
    Transcribing,
    Validating,
}

/// Observable status of the latest background ASR job.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum AsrJobStatus {
    Idle,
    Running {
        job_id: u64,
        stage: AsrStage,
    },
    Completed {
        job_id: u64,
        document: TranscriptDocument,
    },
    Cancelled {
        job_id: u64,
    },
    Failed {
        job_id: u64,
        error: String,
    },
}

enum JobInput {
    WavFile(PathBuf),
    Pcm(Pcm16k),
}

struct PendingJob {
    job_id: u64,
    input: JobInput,
    engine_override: Option<Arc<dyn AsrEngine>>,
    model_id: String,
    model_path: Option<PathBuf>,
    language: LanguageHint,
    prompt: Option<String>,
    cancel: CancelToken,
}

struct WorkerState {
    next_job_id: u64,
    shutdown: bool,
    pending: Option<PendingJob>,
    active_cancel: Option<CancelToken>,
    active_job_id: Option<u64>,
    status: AsrJobStatus,
}

/// Recovers from poisoning: a panic in one job must not abort the next one
/// (`panic = "abort"` would otherwise turn `.expect` into a process exit).
pub(crate) fn lock_recovering<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn lock_state(shared: &Shared) -> std::sync::MutexGuard<'_, WorkerState> {
    lock_recovering(&shared.state)
}

struct Shared {
    state: Mutex<WorkerState>,
    cv: Condvar,
}

/// Preemptible P2 background worker executing local ASR jobs off the UI/render thread.
pub struct P2AsrWorker {
    shared: Arc<Shared>,
    handle: Option<JoinHandle<()>>,
}

impl P2AsrWorker {
    pub fn new(engine: Arc<dyn AsrEngine>) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new(WorkerState {
                next_job_id: 1,
                shutdown: false,
                pending: None,
                active_cancel: None,
                active_job_id: None,
                status: AsrJobStatus::Idle,
            }),
            cv: Condvar::new(),
        });
        let worker_shared = Arc::clone(&shared);
        let handle = std::thread::spawn(move || worker_loop(engine, worker_shared));
        Self {
            shared,
            handle: Some(handle),
        }
    }

    pub fn submit_wav_file(
        &self,
        wav_path: PathBuf,
        model_id: String,
        model_path: Option<PathBuf>,
        language: LanguageHint,
        prompt: Option<String>,
    ) -> u64 {
        self.submit(
            JobInput::WavFile(wav_path),
            None,
            model_id,
            model_path,
            language,
            prompt,
        )
    }

    pub fn submit_wav_file_with_engine(
        &self,
        engine: Arc<dyn AsrEngine>,
        wav_path: PathBuf,
        model_id: String,
        model_path: Option<PathBuf>,
        language: LanguageHint,
        prompt: Option<String>,
    ) -> u64 {
        self.submit(
            JobInput::WavFile(wav_path),
            Some(engine),
            model_id,
            model_path,
            language,
            prompt,
        )
    }

    pub fn submit_pcm(
        &self,
        audio: Pcm16k,
        model_id: String,
        model_path: Option<PathBuf>,
        language: LanguageHint,
        prompt: Option<String>,
    ) -> u64 {
        self.submit(
            JobInput::Pcm(audio),
            None,
            model_id,
            model_path,
            language,
            prompt,
        )
    }

    fn submit(
        &self,
        input: JobInput,
        engine_override: Option<Arc<dyn AsrEngine>>,
        model_id: String,
        model_path: Option<PathBuf>,
        language: LanguageHint,
        prompt: Option<String>,
    ) -> u64 {
        let mut st = lock_state(&self.shared);
        if let Some(prev_cancel) = st.active_cancel.take() {
            prev_cancel.cancel();
        }
        let job_id = st.next_job_id;
        st.next_job_id += 1;
        let cancel = CancelToken::new();
        st.active_job_id = Some(job_id);
        st.active_cancel = Some(cancel.clone());
        st.status = AsrJobStatus::Running {
            job_id,
            stage: AsrStage::LoadingAudio,
        };
        st.pending = Some(PendingJob {
            job_id,
            input,
            engine_override,
            model_id,
            model_path,
            language,
            prompt,
            cancel,
        });
        self.shared.cv.notify_all();
        job_id
    }

    pub fn cancel(&self) {
        let st = lock_state(&self.shared);
        if let Some(cancel) = &st.active_cancel {
            cancel.cancel();
        }
    }

    pub fn status(&self) -> AsrJobStatus {
        lock_state(&self.shared).status.clone()
    }

    pub fn wait_idle(&self) -> AsrJobStatus {
        let mut st = lock_state(&self.shared);
        while st.pending.is_some() || matches!(st.status, AsrJobStatus::Running { .. }) {
            st = self.shared.cv.wait(st).expect("asr worker condvar");
        }
        st.status.clone()
    }
}

impl Drop for P2AsrWorker {
    fn drop(&mut self) {
        {
            let mut st = lock_state(&self.shared);
            st.shutdown = true;
            st.pending = None;
            if let Some(cancel) = &st.active_cancel {
                cancel.cancel();
            }
            self.shared.cv.notify_all();
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn set_stage(shared: &Shared, job_id: u64, stage: AsrStage) {
    let mut st = lock_state(shared);
    if st.active_job_id == Some(job_id) {
        st.status = AsrJobStatus::Running { job_id, stage };
    }
}

fn worker_loop(engine: Arc<dyn AsrEngine>, shared: Arc<Shared>) {
    loop {
        let job = {
            let mut st = lock_state(&shared);
            while st.pending.is_none() && !st.shutdown {
                st = shared.cv.wait(st).expect("asr worker condvar");
            }
            if st.shutdown {
                return;
            }
            st.pending.take().expect("pending job checked")
        };

        let active_engine = job.engine_override.as_deref().unwrap_or(engine.as_ref());
        let result = run_job(active_engine, &shared, &job);
        let mut st = lock_state(&shared);
        if st.active_job_id == Some(job.job_id) {
            st.active_cancel = None;
            st.status = match result {
                Ok(document) => AsrJobStatus::Completed {
                    job_id: job.job_id,
                    document,
                },
                Err(AsrError::Cancelled) => AsrJobStatus::Cancelled { job_id: job.job_id },
                Err(err) => AsrJobStatus::Failed {
                    job_id: job.job_id,
                    error: err.to_string(),
                },
            };
            shared.cv.notify_all();
        }
    }
}

fn run_job(
    engine: &dyn AsrEngine,
    shared: &Shared,
    job: &PendingJob,
) -> Result<TranscriptDocument, AsrError> {
    if job.cancel.is_cancelled() {
        return Err(AsrError::Cancelled);
    }
    let audio = match &job.input {
        JobInput::WavFile(path) => {
            set_stage(shared, job.job_id, AsrStage::LoadingAudio);
            let bytes = std::fs::read(path)?;
            if job.cancel.is_cancelled() {
                return Err(AsrError::Cancelled);
            }
            set_stage(shared, job.job_id, AsrStage::Resampling);
            let (mono, rate) = parse_wav_mono(&bytes)?;
            resample_to_16k(&mono, rate)?
        }
        JobInput::Pcm(pcm) => pcm.clone(),
    };
    if job.cancel.is_cancelled() {
        return Err(AsrError::Cancelled);
    }
    set_stage(shared, job.job_id, AsrStage::Transcribing);
    let max_dur = audio.duration_us();
    let doc = engine.transcribe(&AsrRequest {
        audio,
        model_id: job.model_id.clone(),
        model_path: job.model_path.clone(),
        language: job.language.clone(),
        prompt: job.prompt.clone(),
        cancel: job.cancel.clone(),
    })?;
    if job.cancel.is_cancelled() {
        return Err(AsrError::Cancelled);
    }
    set_stage(shared, job.job_id, AsrStage::Validating);
    validate_transcript(&doc, Some(max_dur))?;
    Ok(doc)
}

#[cfg(test)]
mod lock_tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// A panic in one job used to poison the worker lock; the next `.expect`
    /// then aborted the whole process (`panic = "abort"` in release).
    #[test]
    fn poisoned_state_lock_is_recovered() {
        let m = Arc::new(Mutex::new(1u8));
        let inner = Arc::clone(&m);
        let _ = std::thread::spawn(move || {
            let _guard = inner.lock().unwrap();
            panic!("poison");
        })
        .join();
        assert!(m.is_poisoned());
        assert_eq!(*lock_recovering(&m), 1);
    }
}
