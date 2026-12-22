use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use huanyu_lumen_lib::asr_service::AsrService;
use huanyu_lumen_lib::timeline_session::TimelineSession;
use lumen_asr::{
    AsrEngine, AsrJobStatus, AsrRequest, CancelToken, LanguageHint, MockAsrEngine, ModelSpec,
    ModelStore, Pcm16k, WHISPER_SAMPLE_RATE, WhisperCliConfig, WhisperVulkanEngine,
    validate_transcript,
};
use lumen_ir::{DirProjectStore, ProjectPackage};

static DIR_SEQ: AtomicU64 = AtomicU64::new(0);

fn sample_root() -> PathBuf {
    PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../.scratch/samples/lumen-sample.lumenproj"
    ))
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let seq = DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "lumen-asr-svc-{label}-{}-{seq}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir temp");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn copy_dir(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).expect("mkdir dst");
    for entry in std::fs::read_dir(src).expect("readdir") {
        let entry = entry.expect("entry");
        let to = dst.join(entry.file_name());
        if entry.file_type().expect("type").is_dir() {
            copy_dir(&entry.path(), &to);
        } else {
            std::fs::copy(entry.path(), to).expect("copy");
        }
    }
}

fn test_spec(bytes: &[u8]) -> ModelSpec {
    let digest = lumen_ir::sha256(bytes);
    let hex = digest
        .as_str()
        .strip_prefix("sha256:")
        .expect("sha256 prefix")
        .to_owned();
    ModelSpec {
        id: "ggml-test",
        filename: "ggml-test.bin",
        sha256: Box::leak(hex.into_boxed_str()),
        size_bytes: bytes.len() as u64,
        download_url: "https://example.invalid/ggml-test.bin",
        is_default: true,
    }
}

fn subtitle_texts(state: &serde_json::Value) -> Vec<String> {
    state["tracks"]
        .as_array()
        .expect("tracks")
        .iter()
        .find(|t| t["kind"] == "subtitle")
        .map(|t| {
            t["segments"]
                .as_array()
                .expect("segments")
                .iter()
                .filter_map(|s| s["payload"]["text"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn p2_transcription_persists_manifest_and_updates_timeline_with_single_undo() {
    let tmp = TempDir::new("persist");
    let pkg_dir = tmp.path().join("sample.lumenproj");
    copy_dir(&sample_root(), &pkg_dir);

    let mut timeline = TimelineSession::open_package(&pkg_dir).expect("open copied sample");
    let old_ctx_fp = timeline.context_fingerprint();
    let old_ir = serde_json::to_value(timeline.ir_snapshot()).expect("old ir json");
    let old_subs = subtitle_texts(&old_ir);

    let good_bytes = b"mock-verified-model-v1";
    let models_dir = tmp.path().join("models");
    let service = AsrService::new(
        ModelStore::with_catalog(&models_dir, vec![test_spec(good_bytes)]),
        Arc::new(MockAsrEngine::from_vad_bilingual()),
    );

    let overview_json = serde_json::to_string(&service.overview()).expect("serialize overview");
    let lower = overview_json.to_lowercase();
    assert!(lower.contains("\"models\"") && lower.contains("\"backend\""));
    assert!(!lower.contains("api_key"));
    assert!(!lower.contains("openai"));
    assert!(!lower.contains("anthropic"));

    let mut bad_bytes = good_bytes.to_vec();
    bad_bytes[0] ^= 0x01;
    let bad_src = tmp.path().join("bad.bin");
    std::fs::write(&bad_src, &bad_bytes).expect("write bad");
    assert!(service.import_model_offline("ggml-test", &bad_src).is_err());

    let good_src = tmp.path().join("good.bin");
    std::fs::write(&good_src, good_bytes).expect("write good");
    let imported = service
        .import_model_offline("ggml-test", &good_src)
        .expect("import good");
    assert!(imported.installed);

    service
        .start_transcription(
            &pkg_dir,
            &timeline.ir_snapshot(),
            "ggml-test",
            LanguageHint::Auto,
        )
        .expect("start transcribe");
    let status = service.wait_idle();
    assert!(
        matches!(status, AsrJobStatus::Completed { .. }),
        "got {status:?}"
    );

    let first = service
        .poll_and_apply(&pkg_dir, &mut timeline)
        .expect("first poll");
    assert!(first.applied);
    assert!(first.timeline_state.is_some());
    assert_ne!(timeline.context_fingerprint(), old_ctx_fp);

    let second = service
        .poll_and_apply(&pkg_dir, &mut timeline)
        .expect("second poll");
    assert!(!second.applied, "poll_and_apply must be idempotent");

    ProjectPackage::open_and_verify(&DirProjectStore::open(&pkg_dir))
        .expect("reopen package after transcript persistence");

    let new_ir = serde_json::to_value(timeline.ir_snapshot()).expect("new ir json");
    assert_eq!(new_ir["transcript"]["engine"], "mock");
    assert!(!subtitle_texts(&new_ir).is_empty());

    let undone = timeline.undo().expect("single undo");
    assert_eq!(subtitle_texts(&undone.ir), old_subs);
}

#[test]
fn cancel_transcription_leaves_timeline_and_manifest_untouched() {
    let tmp = TempDir::new("cancel");
    let pkg_dir = tmp.path().join("sample.lumenproj");
    copy_dir(&sample_root(), &pkg_dir);

    let mut timeline = TimelineSession::open_package(&pkg_dir).expect("open copied sample");
    let old_ctx_fp = timeline.context_fingerprint();
    let models_dir = tmp.path().join("models");
    let service = AsrService::new(
        ModelStore::with_catalog(&models_dir, vec![]),
        Arc::new(MockAsrEngine::from_vad_bilingual().with_delay_ms(500)),
    );

    service
        .start_transcription(
            &pkg_dir,
            &timeline.ir_snapshot(),
            "ggml-small",
            LanguageHint::Auto,
        )
        .expect("start slow job");
    std::thread::sleep(Duration::from_millis(30));
    service.cancel_transcription();
    let status = service.wait_idle();
    assert!(
        matches!(status, AsrJobStatus::Cancelled { .. }),
        "got {status:?}"
    );

    let poll = service
        .poll_and_apply(&pkg_dir, &mut timeline)
        .expect("poll cancelled");
    assert!(!poll.applied);
    assert_eq!(timeline.context_fingerprint(), old_ctx_fp);
}

#[test]
#[ignore = "requires LUMEN_WHISPER_CLI and LUMEN_TEST_MODEL_PATH on a real machine"]
fn real_whisper_cli_bilingual_smoke() {
    let cli = std::env::var("LUMEN_WHISPER_CLI").expect("LUMEN_WHISPER_CLI");
    let model = std::env::var("LUMEN_TEST_MODEL_PATH").expect("LUMEN_TEST_MODEL_PATH");
    let engine = WhisperVulkanEngine::new(WhisperCliConfig::new(cli, true));
    let audio = Pcm16k {
        samples: vec![0.0; WHISPER_SAMPLE_RATE as usize * 2],
    };
    let doc = engine
        .transcribe(&AsrRequest {
            audio: audio.clone(),
            model_id: "smoke".into(),
            model_path: Some(PathBuf::from(model)),
            language: LanguageHint::Auto,
            prompt: None,
            cancel: CancelToken::new(),
        })
        .expect("whisper-cli smoke");
    validate_transcript(&doc, Some(audio.duration_us())).expect("monotonic output");
}
