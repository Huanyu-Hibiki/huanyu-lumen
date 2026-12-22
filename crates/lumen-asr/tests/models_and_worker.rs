use std::path::Path;
use std::time::Duration;

use lumen_asr::{
    AsrEngine, AsrError, AsrJobStatus, AsrRequest, BUILTIN_MODELS, CancelToken, DownloadProgress,
    LanguageHint, MockAsrEngine, ModelDownloader, ModelSpec, ModelStore, P2AsrWorker, Pcm16k,
    WHISPER_SAMPLE_RATE, WhisperCliConfig, WhisperMetalEngine, WhisperVulkanEngine,
    validate_transcript, write_wav_16k_pcm16,
};
use sha2::{Digest, Sha256};

fn hex_sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn test_spec(bytes: &[u8]) -> ModelSpec {
    ModelSpec {
        id: "ggml-test",
        filename: "ggml-test.bin",
        sha256: Box::leak(hex_sha256(bytes).into_boxed_str()),
        size_bytes: bytes.len() as u64,
        download_url: "https://example.invalid/ggml-test.bin",
        is_default: true,
    }
}

struct FakeDownloader {
    payload: Vec<u8>,
    cancel_midway: bool,
}

impl ModelDownloader for FakeDownloader {
    fn download_to(
        &self,
        _url: &str,
        dest_tmp: &Path,
        total_hint: Option<u64>,
        cancel: &CancelToken,
        on_progress: &mut dyn FnMut(DownloadProgress),
    ) -> Result<(), AsrError> {
        let half = self.payload.len() / 2;
        std::fs::write(dest_tmp, &self.payload[..half])?;
        on_progress(DownloadProgress {
            downloaded_bytes: half as u64,
            total_bytes: total_hint,
        });
        if self.cancel_midway {
            cancel.cancel();
            return Err(AsrError::Cancelled);
        }
        std::fs::write(dest_tmp, &self.payload)?;
        on_progress(DownloadProgress {
            downloaded_bytes: self.payload.len() as u64,
            total_bytes: total_hint,
        });
        Ok(())
    }
}

fn assert_no_tmp_files(dir: &Path) {
    if !dir.exists() {
        return;
    }
    for entry in std::fs::read_dir(dir).expect("read_dir") {
        let name = entry
            .expect("entry")
            .file_name()
            .to_string_lossy()
            .into_owned();
        assert!(!name.contains(".tmp-"), "leftover temp file: {name}");
    }
}

#[test]
fn builtin_catalog_pins_small_default_and_large_v3_turbo_sha256() {
    let small = BUILTIN_MODELS
        .iter()
        .find(|m| m.id == "ggml-small")
        .expect("ggml-small present");
    assert!(small.is_default);
    assert_eq!(small.filename, "ggml-small.bin");
    assert_eq!(small.size_bytes, 487_601_967);
    assert_eq!(
        small.sha256,
        "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b"
    );

    let turbo = BUILTIN_MODELS
        .iter()
        .find(|m| m.id == "ggml-large-v3-turbo")
        .expect("ggml-large-v3-turbo present");
    assert!(!turbo.is_default);
    assert_eq!(turbo.filename, "ggml-large-v3-turbo.bin");
    assert_eq!(turbo.size_bytes, 1_624_555_275);
    assert_eq!(
        turbo.sha256,
        "1fc70f774d38eb169993ac391eea357ef47c88757ef72ee5943879b7e8e2bc69"
    );
}

#[test]
fn offline_import_accepts_valid_sha256_and_rejects_tampered_bytes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store_dir = dir.path().join("models");
    let good_bytes = b"verified-whisper-model-weights-v1";
    let spec = test_spec(good_bytes);
    let store = ModelStore::with_catalog(&store_dir, vec![spec]);

    // 1-byte tampered import must fail and leave no dest or temp files.
    let mut bad_bytes = good_bytes.to_vec();
    bad_bytes[0] ^= 0x01;
    let bad_src = dir.path().join("bad.bin");
    std::fs::write(&bad_src, &bad_bytes).expect("write bad");
    let err = store.import_offline("ggml-test", &bad_src).unwrap_err();
    assert!(
        matches!(err, AsrError::Sha256Mismatch { .. }),
        "got {err:?}"
    );
    assert!(!store_dir.join("ggml-test.bin").exists());
    assert_no_tmp_files(&store_dir);

    // Valid import installs cleanly and verifies.
    let good_src = dir.path().join("good.bin");
    std::fs::write(&good_src, good_bytes).expect("write good");
    let installed = store
        .import_offline("ggml-test", &good_src)
        .expect("import valid");
    assert_eq!(installed, store_dir.join("ggml-test.bin"));
    assert_eq!(
        store.resolve_verified("ggml-test").expect("verify"),
        installed
    );
    let statuses = store.list_statuses();
    assert_eq!(statuses.len(), 1);
    assert!(statuses[0].installed);
    assert_no_tmp_files(&store_dir);

    // Post-install bit flip must be caught by resolve_verified.
    std::fs::write(&installed, &bad_bytes).expect("corrupt installed");
    assert!(matches!(
        store.resolve_verified("ggml-test"),
        Err(AsrError::Sha256Mismatch { .. })
    ));
}

#[test]
fn download_verifies_sha256_and_cleans_up_on_cancel_or_corruption() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store_dir = dir.path().join("models");
    let good_bytes = b"downloaded-whisper-model-weights-v1";
    let spec = test_spec(good_bytes);
    let store = ModelStore::with_catalog(&store_dir, vec![spec]);

    // Cancelled download cleans up temp file.
    let cancel_dl = FakeDownloader {
        payload: good_bytes.to_vec(),
        cancel_midway: true,
    };
    let cancel = CancelToken::new();
    let mut seen_bytes = 0_u64;
    let err = store
        .download("ggml-test", &cancel_dl, &cancel, &mut |p| {
            seen_bytes = p.downloaded_bytes
        })
        .unwrap_err();
    assert!(matches!(err, AsrError::Cancelled), "got {err:?}");
    assert!(seen_bytes > 0);
    assert!(!store_dir.join("ggml-test.bin").exists());
    assert_no_tmp_files(&store_dir);

    // Corrupt download cleans up temp file and rejects digest.
    let mut corrupt = good_bytes.to_vec();
    corrupt[3] ^= 0xFF;
    let corrupt_dl = FakeDownloader {
        payload: corrupt,
        cancel_midway: false,
    };
    let err = store
        .download("ggml-test", &corrupt_dl, &CancelToken::new(), &mut |_| {})
        .unwrap_err();
    assert!(
        matches!(err, AsrError::Sha256Mismatch { .. }),
        "got {err:?}"
    );
    assert!(!store_dir.join("ggml-test.bin").exists());
    assert_no_tmp_files(&store_dir);

    // Valid download installs atomically.
    let ok_dl = FakeDownloader {
        payload: good_bytes.to_vec(),
        cancel_midway: false,
    };
    let path = store
        .download("ggml-test", &ok_dl, &CancelToken::new(), &mut |p| {
            seen_bytes = p.downloaded_bytes
        })
        .expect("download valid");
    assert_eq!(seen_bytes, good_bytes.len() as u64);
    assert!(path.exists());
    assert_no_tmp_files(&store_dir);
    store.remove("ggml-test").expect("remove");
    assert!(!path.exists());
}

#[test]
fn whisper_cli_engines_report_backends_and_fail_cleanly_when_missing() {
    let missing = Path::new("Z:/nonexistent/whisper-cli-missing.exe");
    let vulkan = WhisperVulkanEngine::new(WhisperCliConfig::new(missing, true));
    let cpu = WhisperVulkanEngine::new(WhisperCliConfig::new(missing, false));
    let metal = WhisperMetalEngine::new(WhisperCliConfig::new(missing, true));

    assert_eq!(vulkan.backend_id(), "whisper-vulkan");
    assert_eq!(cpu.backend_id(), "whisper-cpu");
    assert_eq!(metal.backend_id(), "whisper-metal");
    assert!(!vulkan.is_available());
    assert!(!metal.is_available());

    let req = AsrRequest {
        audio: Pcm16k {
            samples: vec![0.0; WHISPER_SAMPLE_RATE as usize],
        },
        model_id: "ggml-small".into(),
        model_path: None,
        language: LanguageHint::Auto,
        prompt: None,
        cancel: CancelToken::new(),
    };
    assert!(matches!(
        vulkan.transcribe(&req),
        Err(AsrError::EngineUnavailable {
            backend: "whisper-vulkan",
            ..
        })
    ));
    assert!(matches!(
        metal.transcribe(&req),
        Err(AsrError::EngineUnavailable {
            backend: "whisper-metal",
            ..
        })
    ));
}

#[test]
fn p2_worker_completes_bilingual_job_and_supports_cancellation() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut samples = vec![0.0_f32; WHISPER_SAMPLE_RATE as usize * 3];
    for (i, s) in samples[4_800..22_400].iter_mut().enumerate() {
        *s = 0.4 * (std::f32::consts::TAU * 300.0 * i as f32 / WHISPER_SAMPLE_RATE as f32).sin();
    }
    let wav = write_wav_16k_pcm16(&Pcm16k {
        samples: samples.clone(),
    });
    let wav_path = dir.path().join("mic.wav");
    std::fs::write(&wav_path, wav).expect("write wav");

    let worker = P2AsrWorker::new(std::sync::Arc::new(MockAsrEngine::from_vad_bilingual()));
    let job1 = worker.submit_wav_file(
        wav_path,
        "ggml-small".into(),
        None,
        LanguageHint::Auto,
        None,
    );
    match worker.wait_idle() {
        AsrJobStatus::Completed { job_id, document } => {
            assert_eq!(job_id, job1);
            validate_transcript(&document, Some(lumen_ir::TimeUs(3_000_000)))
                .expect("worker output valid");
        }
        other => panic!("expected Completed, got {other:?}"),
    }

    let slow_worker = P2AsrWorker::new(std::sync::Arc::new(
        MockAsrEngine::from_vad_bilingual().with_delay_ms(500),
    ));
    let job2 = slow_worker.submit_pcm(
        Pcm16k { samples },
        "ggml-small".into(),
        None,
        LanguageHint::Auto,
        None,
    );
    std::thread::sleep(Duration::from_millis(40));
    slow_worker.cancel();
    match slow_worker.wait_idle() {
        AsrJobStatus::Cancelled { job_id } => assert_eq!(job_id, job2),
        other => panic!("expected Cancelled, got {other:?}"),
    }
}
