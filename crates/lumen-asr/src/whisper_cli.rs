use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use lumen_ir::{TimeUs, WordSpan};
use serde::Deserialize;

use crate::audio::write_wav_16k_pcm16;
use crate::engine::{AsrEngine, AsrRequest};
use crate::error::AsrError;
use crate::schema::{TranscriptDocument, TranscriptSegment, validate_transcript};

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
        "whisper-metal"
    }

    fn is_available(&self) -> bool {
        self.config.binary_path.is_file()
    }

    fn transcribe(&self, request: &AsrRequest) -> Result<TranscriptDocument, AsrError> {
        run_whisper_cli(&self.config, self.backend_id(), request)
    }
}

/// Locates a local `whisper-cli` binary via `LUMEN_WHISPER_CLI`, executable sibling dir, or `PATH`.
pub fn discover_whisper_cli() -> Option<PathBuf> {
    if let Ok(env_path) = std::env::var("LUMEN_WHISPER_CLI") {
        let p = PathBuf::from(env_path);
        if p.is_file() {
            return Some(p);
        }
    }
    let exe_name = if cfg!(windows) {
        "whisper-cli.exe"
    } else {
        "whisper-cli"
    };
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        let sibling = parent.join(exe_name);
        if sibling.is_file() {
            return Some(sibling);
        }
    }
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(exe_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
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
    let doc = parse_whisper_cli_json(
        &json_bytes,
        TimeUs(0),
        request.audio.duration_us(),
        backend,
        &request.model_id,
    )?;
    validate_transcript(&doc, Some(request.audio.duration_us()))?;
    Ok(doc)
}

#[derive(Deserialize)]
struct CliOutput {
    #[serde(default)]
    result: CliResult,
    #[serde(default)]
    transcription: Vec<CliSegment>,
}

#[derive(Default, Deserialize)]
struct CliResult {
    #[serde(default)]
    language: String,
}

#[derive(Deserialize)]
struct CliOffsets {
    from: i64,
    to: i64,
}

#[derive(Deserialize)]
struct CliSegment {
    offsets: CliOffsets,
    #[serde(default)]
    text: String,
    #[serde(default)]
    tokens: Vec<CliToken>,
}

#[derive(Deserialize)]
struct CliToken {
    text: String,
    #[serde(default)]
    offsets: Option<CliOffsets>,
    #[serde(default)]
    p: f32,
}

fn is_special_token(raw: &str) -> bool {
    let t = raw.trim();
    t.is_empty()
        || (t.starts_with("[_") && t.ends_with(']'))
        || (t.starts_with("<|") && t.ends_with("|>"))
}

fn is_ascii_word_piece(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '\'' || c == '-')
}

/// Parses `whisper-cli -ojf` JSON into a validated, strictly monotonic [`TranscriptDocument`].
pub fn parse_whisper_cli_json(
    bytes: &[u8],
    offset_us: TimeUs,
    max_duration_us: TimeUs,
    engine: &str,
    model: &str,
) -> Result<TranscriptDocument, AsrError> {
    let parsed: CliOutput = serde_json::from_slice(bytes)?;
    let max_us = max_duration_us.0.max(0);
    let mut prev_seg_end = 0_i64;
    let mut segments = Vec::with_capacity(parsed.transcription.len());

    for seg in parsed.transcription {
        let seg_start =
            (seg.offsets.from.saturating_mul(1_000) + offset_us.0).clamp(prev_seg_end, max_us);
        let seg_end = (seg.offsets.to.saturating_mul(1_000) + offset_us.0).clamp(seg_start, max_us);

        let mut words: Vec<WordSpan> = Vec::new();
        let mut prev_word_end = seg_start;
        for tok in seg.tokens {
            if is_special_token(&tok.text) {
                continue;
            }
            let has_leading_space = tok.text.starts_with(|c: char| c.is_whitespace());
            let trimmed = tok.text.trim();
            let conf = if tok.p.is_finite() {
                tok.p.clamp(0.0, 1.0)
            } else {
                0.0
            };
            let (raw_s, raw_e) = match tok.offsets {
                Some(off) => (
                    off.from.saturating_mul(1_000) + offset_us.0,
                    off.to.saturating_mul(1_000) + offset_us.0,
                ),
                None => (prev_word_end, seg_end),
            };
            if !has_leading_space
                && let Some(last) = words.last_mut()
                && is_ascii_word_piece(&last.word)
                && is_ascii_word_piece(trimmed)
            {
                last.word.push_str(trimmed);
                last.source[1] = TimeUs(raw_e.clamp(last.source[1].0, seg_end));
                last.confidence = last.confidence.min(conf);
                prev_word_end = last.source[1].0;
                continue;
            }
            let w_start = raw_s.clamp(prev_word_end, seg_end);
            let w_end = raw_e.clamp(w_start, seg_end);
            words.push(WordSpan {
                word: trimmed.to_owned(),
                source: [TimeUs(w_start), TimeUs(w_end)],
                confidence: conf,
                corrected_from: None,
            });
            prev_word_end = w_end;
        }

        segments.push(TranscriptSegment {
            source: [TimeUs(seg_start), TimeUs(seg_end)],
            text: seg.text.trim().to_owned(),
            words,
        });
        prev_seg_end = seg_end;
    }

    let doc = TranscriptDocument {
        engine: engine.to_owned(),
        model: model.to_owned(),
        language: if parsed.result.language.is_empty() {
            "auto".to_owned()
        } else {
            parsed.result.language
        },
        segments,
    };
    validate_transcript(&doc, Some(max_duration_us))?;
    Ok(doc)
}
