use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use lumen_ir::TimeUs;

use crate::audio::write_wav_16k_pcm16;
use crate::engine::{AsrEngine, AsrRequest};
use crate::error::AsrError;
use crate::schema::{TranscriptDocument, validate_transcript};
pub use crate::whisper_json::parse_whisper_cli_json;

static RUN_SEQ: AtomicU64 = AtomicU64::new(0);

/// Configuration for invoking a local `whisper.cpp` CLI binary (`whisper-cli`).
#[derive(Debug, Clone)]
pub struct WhisperCliConfig {
    pub binary_path: PathBuf,
    pub use_gpu: bool,
    pub threads: Option<usize>,
}

impl WhisperCliConfig {
    pub fn new(binary_path: impl Into<PathBuf>, use_gpu: bool) -> Self {
        Self {
            binary_path: binary_path.into(),
            use_gpu,
            threads: None,
        }
    }
}

/// Windows Vulkan (or CPU fallback) `whisper.cpp` CLI adapter.
#[derive(Debug, Clone)]
pub struct WhisperVulkanEngine {
    config: WhisperCliConfig,
}

impl WhisperVulkanEngine {
    pub fn new(config: WhisperCliConfig) -> Self {
        Self { config }
    }
}

impl AsrEngine for WhisperVulkanEngine {
    fn backend_id(&self) -> &'static str {
        if self.config.use_gpu {
            "whisper-vulkan"
        } else {
            "whisper-cpu"
        }
    }

    fn is_available(&self) -> bool {
        self.config.binary_path.is_file()
    }

    fn transcribe(&self, request: &AsrRequest) -> Result<TranscriptDocument, AsrError> {
        run_whisper_cli(&self.config, self.backend_id(), request)
    }
}

/// macOS Metal/CoreML `whisper.cpp` CLI adapter.
#[derive(Debug, Clone)]
pub struct WhisperMetalEngine {
    config: WhisperCliConfig,
}

impl WhisperMetalEngine {
    pub fn new(config: WhisperCliConfig) -> Self {
        Self { config }
    }
}

impl AsrEngine for WhisperMetalEngine {
    fn backend_id(&self) -> &'static str {
        if self.config.use_gpu {
            "whisper-metal"
        } else {
            "whisper-cpu"
        }
    }

    fn is_available(&self) -> bool {
        self.config.binary_path.is_file()
    }

    fn transcribe(&self, request: &AsrRequest) -> Result<TranscriptDocument, AsrError> {
        run_whisper_cli(&self.config, self.backend_id(), request)
    }
}

/// Labels the backend by what `whisper-cli` actually reported, not by what we
/// asked for: a CPU-only build silently ignores GPU requests.
pub fn detect_whisper_backend(stderr: &str, requested_gpu: bool) -> &'static str {
    if requested_gpu && stderr.to_ascii_lowercase().contains("using metal backend") {
        "whisper-metal"
    } else {
        "whisper-cpu"
    }
}

fn default_exe_name() -> &'static str {
    if cfg!(windows) {
        "whisper-cli.exe"
    } else {
        "whisper-cli"
    }
}

fn managed_bin_path(exe_name: &str) -> Option<PathBuf> {
    if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(|base| {
            PathBuf::from(base)
                .join("huanyu-lumen")
                .join("bin")
                .join(exe_name)
        })
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|home| {
            PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("huanyu-lumen")
                .join("bin")
                .join(exe_name)
        })
    } else {
        std::env::var_os("HOME").map(|home| {
            PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("huanyu-lumen")
                .join("bin")
                .join(exe_name)
        })
    }
}

/// Locates a local `whisper-cli` binary via `LUMEN_WHISPER_CLI`, executable sibling dir,
/// the managed app bin dir, or `PATH`.
pub fn discover_whisper_cli() -> Option<PathBuf> {
    if let Ok(env_path) = std::env::var("LUMEN_WHISPER_CLI") {
        let p = PathBuf::from(env_path);
        if p.is_file() {
            return Some(p);
        }
    }
    let exe_name = default_exe_name();
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        let sibling = parent.join(exe_name);
        if sibling.is_file() {
            return Some(sibling);
        }
    }
    if let Some(managed) = managed_bin_path(exe_name)
        && managed.is_file()
    {
        return Some(managed);
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(exe_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        for fallback_dir in ["/opt/homebrew/bin", "/usr/local/bin"] {
            let candidate = PathBuf::from(fallback_dir).join(exe_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Selects the real platform `whisper.cpp` backend without silently falling back to a mock.
pub fn detect_best_engine() -> Arc<dyn AsrEngine> {
    let bin = discover_whisper_cli().unwrap_or_else(|| PathBuf::from(default_exe_name()));
    #[cfg(target_os = "macos")]
    {
        let use_gpu = std::env::var("LUMEN_WHISPER_NO_GPU").ok().as_deref() != Some("1");
        Arc::new(WhisperMetalEngine::new(WhisperCliConfig::new(bin, use_gpu)))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let gpu_allowed = std::env::var("LUMEN_WHISPER_NO_GPU").ok().as_deref() != Some("1");
        let use_gpu = gpu_allowed
            && (bin
                .parent()
                .is_some_and(|p| p.join("ggml-vulkan.dll").is_file())
                || !bin.is_file());
        Arc::new(WhisperVulkanEngine::new(WhisperCliConfig::new(
            bin, use_gpu,
        )))
    }
}

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn create() -> Result<Self, AsrError> {
        let seq = RUN_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("lumen-asr-{}-{seq}", std::process::id()));
        fs::create_dir_all(&dir)?;
        Ok(Self(dir))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run_whisper_cli(
    config: &WhisperCliConfig,
    backend: &'static str,
    request: &AsrRequest,
) -> Result<TranscriptDocument, AsrError> {
    if !config.binary_path.is_file() {
        return Err(AsrError::EngineUnavailable {
            backend,
            hint: format!(
                "whisper-cli not found at {}; install whisper.cpp or set LUMEN_WHISPER_CLI",
                config.binary_path.display()
            ),
        });
    }
    let model_path = request
        .model_path
        .as_deref()
        .filter(|p| p.is_file())
        .ok_or_else(|| AsrError::ModelNotFound(request.model_id.clone()))?;
    if request.cancel.is_cancelled() {
        return Err(AsrError::Cancelled);
    }

    let tmp = TempDirGuard::create()?;
    let wav_path = tmp.path().join("input.wav");
    let out_prefix = tmp.path().join("out");
    let out_json = tmp.path().join("out.json");
    let stderr_path = tmp.path().join("stderr.log");
    fs::write(&wav_path, write_wav_16k_pcm16(&request.audio))?;
    // Write stderr to a file instead of a pipe so polling `try_wait` can never deadlock on a full buffer.
    let stderr_file = File::create(&stderr_path)?;

    let mut cmd = Command::new(&config.binary_path);
    cmd.args(["-m"])
        .arg(model_path)
        .args(["-f"])
        .arg(&wav_path)
        .args(["-l", request.language.as_whisper_arg(), "-ojf", "-of"])
        .arg(&out_prefix)
        .arg("--split-on-word")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(stderr_file));
    if !config.use_gpu {
        cmd.arg("-ng");
    }
    if let Some(threads) = config.threads {
        cmd.args(["-t", &threads.to_string()]);
    }
    if let Some(prompt) = &request.prompt {
        cmd.args(["--prompt", prompt]);
    }

    let mut child = cmd.spawn()?;
    loop {
        if request.cancel.is_cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(AsrError::Cancelled);
        }
        match child.try_wait()? {
            Some(status) if status.success() => break,
            Some(status) => {
                let stderr = fs::read_to_string(&stderr_path).unwrap_or_default();
                return Err(AsrError::ProcessFailed {
                    code: status.code(),
                    stderr: stderr.trim().to_owned(),
                });
            }
            None => std::thread::sleep(Duration::from_millis(25)),
        }
    }

    let json_bytes = fs::read(&out_json)?;
    let observed = detect_whisper_backend(
        &fs::read_to_string(&stderr_path).unwrap_or_default(),
        config.use_gpu,
    );
    let doc = parse_whisper_cli_json(
        &json_bytes,
        TimeUs(0),
        request.audio.duration_us(),
        observed,
        &request.model_id,
    )?;
    validate_transcript(&doc, Some(request.audio.duration_us()))?;
    Ok(doc)
}
