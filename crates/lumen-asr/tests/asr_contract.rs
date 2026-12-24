use std::f32::consts::TAU;
use std::path::{Path, PathBuf};

use lumen_asr::{
    AsrEngine, AsrError, AsrRequest, CancelToken, LanguageHint, MockAsrEngine, Pcm16k,
    TranscriptDocument, TranscriptSegment, VadConfig, WHISPER_SAMPLE_RATE, WhisperCliConfig,
    WhisperMetalEngine, WhisperVulkanEngine, detect_speech_spans, parse_wav_mono,
    parse_whisper_cli_json, resample_to_16k, transcript_to_subtitle_segments, validate_transcript,
    write_wav_16k_pcm16,
};
use lumen_ir::{AnchorKind, Payload, SegmentAnchor, TimeUs, WordSpan};

fn build_pcm16_wav(sample_rate: u32, channels: u16, interleaved: &[i16]) -> Vec<u8> {
    let data_len = (interleaved.len() * 2) as u32;
    let byte_rate = sample_rate * u32::from(channels) * 2;
    let block_align = channels * 2;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&16_u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in interleaved {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f32 = samples.iter().map(|s| s * s).sum();
    (sum / samples.len() as f32).sqrt()
}

fn assert_strictly_monotonic(doc: &TranscriptDocument, max_duration: TimeUs) {
    let mut prev_seg_end = TimeUs(0);
    for seg in &doc.segments {
        assert!(seg.source[0] >= prev_seg_end, "segment overlap: {seg:?}");
        assert!(seg.source[0] <= seg.source[1], "reversed segment: {seg:?}");
        assert!(seg.source[1] <= max_duration, "segment OOB: {seg:?}");
        let mut prev_word_end = seg.source[0];
        for w in &seg.words {
            assert!(w.source[0] >= prev_word_end, "word overlap: {w:?}");
            assert!(w.source[0] <= w.source[1], "reversed word: {w:?}");
            assert!(w.source[1] <= seg.source[1], "word OOB: {w:?}");
            assert!(w.confidence.is_finite() && (0.0..=1.0).contains(&w.confidence));
            prev_word_end = w.source[1];
        }
        prev_seg_end = seg.source[1];
    }
}

fn synthetic_bilingual_pcm16k() -> Pcm16k {
    let total = WHISPER_SAMPLE_RATE as usize * 6;
    let mut samples = vec![0.0_f32; total];
    let bursts = [
        (300_usize, 1400_usize, 260.0_f32),
        (2100, 3500, 340.0),
        (4200, 5400, 440.0),
    ];
    for (start_ms, end_ms, freq) in bursts {
        let s = start_ms * WHISPER_SAMPLE_RATE as usize / 1000;
        let e = end_ms * WHISPER_SAMPLE_RATE as usize / 1000;
        for (i, slot) in samples[s..e].iter_mut().enumerate() {
            *slot = 0.35 * (TAU * freq * i as f32 / WHISPER_SAMPLE_RATE as f32).sin();
        }
    }
    Pcm16k { samples }
}

#[test]
fn sample_raw_transcript_roundtrips_and_projects_to_source_anchored_subtitles() {
    let sample_json = r#"{"engine":"xtask-sample","language":"zh+en","model":"none","segments":[{"source":[800000,3600000],"text":"大家好，欢迎来到Lumen教程","words":[{"confidence":0.95,"source":[800000,1400000],"word":"大家好"},{"confidence":0.95,"source":[2400000,3000000],"word":"Lumen"}]}]}"#;
    let doc: TranscriptDocument = serde_json::from_str(sample_json).expect("deserialize literal");
    validate_transcript(&doc, Some(TimeUs(30_000_000))).expect("literal transcript valid");

    let segs = transcript_to_subtitle_segments(&doc, "m_mic");
    assert_eq!(segs.len(), 1);
    assert_eq!(segs[0].id, "u1");
    match &segs[0].anchor {
        SegmentAnchor::Derived { anchor } => {
            assert_eq!(anchor.kind, AnchorKind::Source);
            assert_eq!(anchor.material_id, "m_mic");
            assert_eq!(anchor.source, [TimeUs(800_000), TimeUs(3_600_000)]);
        }
        other => panic!("expected Derived SourceAnchor, got {other:?}"),
    }
    let serialized = serde_json::to_value(&segs).expect("serialize");
    let raw = serialized.to_string();
    assert!(!raw.contains("_ms"), "forbidden ms key in {raw}");
    assert!(serialized[0]["anchor"]["source"][0].is_i64());

    let sample_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.scratch/samples/lumen-sample.lumenproj/transcript/raw.json");
    if sample_path.exists() {
        let bytes = std::fs::read(&sample_path).expect("read sample raw.json");
        let file_doc: TranscriptDocument = serde_json::from_slice(&bytes).expect("parse sample");
        validate_transcript(&file_doc, Some(TimeUs(30_000_000))).expect("sample valid");
        let file_segs = transcript_to_subtitle_segments(&file_doc, "m_mic");
        assert_eq!(file_segs.len(), file_doc.segments.len());
    }
}

#[test]
fn resamples_48khz_stereo_to_16khz_mono_and_roundtrips_wav() {
    let rate = 48_000_u32;
    let total_frames = rate as usize * 2; // 2.0 s
    let mut interleaved = Vec::with_capacity(total_frames * 2);
    for i in 0..total_frames {
        let t = i as f32 / rate as f32;
        let sample = if t < 0.7 {
            0.5 * (TAU * 440.0 * t).sin()
        } else if t < 1.3 {
            0.0
        } else {
            0.5 * (TAU * 880.0 * t).sin()
        };
        let q = (sample * i16::MAX as f32) as i16;
        interleaved.push(q);
        interleaved.push(q);
    }
    let wav = build_pcm16_wav(rate, 2, &interleaved);
    let (mono, parsed_rate) = parse_wav_mono(&wav).expect("parse wav");
    assert_eq!(parsed_rate, 48_000);
    assert_eq!(mono.len(), total_frames);

    let pcm16 = resample_to_16k(&mono, parsed_rate).expect("resample");
    assert!((pcm16.duration_us().0 - 2_000_000).abs() <= 1_000);

    let tone_a = rms(&pcm16.samples[1_600..9_600]);
    let silence = rms(&pcm16.samples[12_800..19_200]);
    let tone_b = rms(&pcm16.samples[22_400..30_400]);
    assert!(tone_a > 0.2, "tone_a rms too low: {tone_a}");
    assert!(tone_b > 0.2, "tone_b rms too low: {tone_b}");
    assert!(silence < 0.01, "silence rms too high: {silence}");

    let encoded = write_wav_16k_pcm16(&pcm16);
    let (rt_samples, rt_rate) = parse_wav_mono(&encoded).expect("roundtrip parse");
    assert_eq!(rt_rate, WHISPER_SAMPLE_RATE);
    assert_eq!(rt_samples.len(), pcm16.samples.len());
}

#[test]
fn vad_detects_separated_speech_spans_and_sample_mic_wav() {
    let pcm = synthetic_bilingual_pcm16k();
    let spans = detect_speech_spans(&pcm, VadConfig::default());
    assert_eq!(spans.len(), 3, "expected 3 speech spans, got {spans:?}");
    let mut prev_end = TimeUs(0);
    for span in &spans {
        assert!(span.start_us >= prev_end);
        assert!(span.start_us < span.end_us);
        assert!(span.end_us <= pcm.duration_us());
        prev_end = span.end_us;
    }

    let mic_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.scratch/samples/lumen-sample.lumenproj/media/mic.wav");
    if mic_path.exists() {
        let bytes = std::fs::read(&mic_path).expect("read mic.wav");
        let (mono, rate) = parse_wav_mono(&bytes).expect("parse mic.wav");
        let pcm_mic = resample_to_16k(&mono, rate).expect("resample mic.wav");
        assert!((pcm_mic.duration_us().0 - 30_000_000).abs() <= 5_000);
        let mic_spans = detect_speech_spans(&pcm_mic, VadConfig::default());
        assert!(
            mic_spans.len() >= 5,
            "expected >= 5 spans in sample mic.wav, got {}",
            mic_spans.len()
        );
    }
}

#[test]
fn mock_asr_bilingual_fixture_enforces_monotonic_word_timestamps() {
    let audio = synthetic_bilingual_pcm16k();
    let max_dur = audio.duration_us();
    let engine = MockAsrEngine::from_vad_bilingual();
    assert_eq!(engine.backend_id(), "mock");
    assert!(engine.is_available());

    let doc = engine
        .transcribe(&AsrRequest {
            audio,
            model_id: "ggml-small".into(),
            model_path: None,
            language: LanguageHint::Auto,
            prompt: None,
            cancel: CancelToken::new(),
        })
        .expect("mock transcribe");
    assert!(!doc.segments.is_empty());
    validate_transcript(&doc, Some(max_dur)).expect("mock output valid");
    assert_strictly_monotonic(&doc, max_dur);

    let all_text: String = doc
        .segments
        .iter()
        .flat_map(|s| s.words.iter().map(|w| w.word.as_str()))
        .collect();
    assert!(
        all_text
            .chars()
            .any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
    );
    assert!(all_text.chars().any(|c| c.is_ascii_alphabetic()));
}

#[test]
fn validator_rejects_non_monotonic_oob_and_bad_confidence() {
    let base = |segments: Vec<TranscriptSegment>| TranscriptDocument {
        engine: "mock".into(),
        model: "ggml-small".into(),
        language: "zh+en".into(),
        segments,
    };
    let word = |w: &str, s: i64, e: i64, c: f32| WordSpan {
        word: w.into(),
        source: [TimeUs(s), TimeUs(e)],
        confidence: c,
        corrected_from: None,
    };
    let seg = |s: i64, e: i64, words: Vec<WordSpan>| TranscriptSegment {
        source: [TimeUs(s), TimeUs(e)],
        text: "test".into(),
        words,
    };

    let reversed_word = base(vec![seg(
        0,
        1_000_000,
        vec![word("a", 500_000, 400_000, 0.9)],
    )]);
    assert!(matches!(
        validate_transcript(&reversed_word, Some(TimeUs(2_000_000))),
        Err(AsrError::NonMonotonicTimestamp { .. })
    ));

    let overlapping_words = base(vec![seg(
        0,
        1_000_000,
        vec![
            word("a", 100_000, 600_000, 0.9),
            word("b", 500_000, 800_000, 0.9),
        ],
    )]);
    assert!(matches!(
        validate_transcript(&overlapping_words, Some(TimeUs(2_000_000))),
        Err(AsrError::NonMonotonicTimestamp { .. })
    ));

    let overlapping_segs = base(vec![
        seg(0, 1_000_000, vec![]),
        seg(900_000, 1_500_000, vec![]),
    ]);
    assert!(matches!(
        validate_transcript(&overlapping_segs, Some(TimeUs(2_000_000))),
        Err(AsrError::NonMonotonicTimestamp { .. })
    ));

    let word_oob = base(vec![seg(
        100_000,
        500_000,
        vec![word("a", 100_000, 600_000, 0.9)],
    )]);
    assert!(matches!(
        validate_transcript(&word_oob, Some(TimeUs(2_000_000))),
        Err(AsrError::OutOfBoundsTimestamp { .. })
    ));

    let seg_oob = base(vec![seg(0, 3_000_000, vec![])]);
    assert!(matches!(
        validate_transcript(&seg_oob, Some(TimeUs(2_000_000))),
        Err(AsrError::OutOfBoundsTimestamp { .. })
    ));

    let negative = base(vec![seg(-10, 500_000, vec![])]);
    assert!(matches!(
        validate_transcript(&negative, Some(TimeUs(2_000_000))),
        Err(AsrError::OutOfBoundsTimestamp { .. })
    ));

    let bad_conf = base(vec![seg(0, 500_000, vec![word("a", 0, 500_000, f32::NAN)])]);
    assert!(matches!(
        validate_transcript(&bad_conf, Some(TimeUs(2_000_000))),
        Err(AsrError::InvalidConfidence { .. })
    ));
    let high_conf = base(vec![seg(0, 500_000, vec![word("a", 0, 500_000, 1.2)])]);
    assert!(matches!(
        validate_transcript(&high_conf, Some(TimeUs(2_000_000))),
        Err(AsrError::InvalidConfidence { .. })
    ));
}

#[test]
fn parses_whisper_cli_ojf_bilingual_json_and_merges_latin_subwords() {
    let json = r#"{
      "result": { "language": "zh" },
      "transcription": [
        {
          "offsets": { "from": 100, "to": 1400 },
          "text": "点击 Deploy 部署",
          "tokens": [
            { "text": "[_BEG_]", "offsets": { "from": 100, "to": 100 }, "id": 50364, "p": 0.99, "t_dtw": -1 },
            { "text": "点", "offsets": { "from": 100, "to": 320 }, "id": 10, "p": 0.92, "t_dtw": 20 },
            { "text": "击", "offsets": { "from": 310, "to": 550 }, "id": 11, "p": 0.90, "t_dtw": 40 },
            { "text": " De", "offsets": { "from": 560, "to": 780 }, "id": 12, "p": 0.88, "t_dtw": 60 },
            { "text": "ploy", "offsets": { "from": 780, "to": 1050 }, "id": 13, "p": 0.84, "t_dtw": 80 },
            { "text": "部署", "offsets": { "from": 1060, "to": 1380 }, "id": 14, "p": 0.95, "t_dtw": 110 },
            { "text": "[_TT_70]", "offsets": { "from": 1400, "to": 1400 }, "id": 50434, "p": 0.99, "t_dtw": -1 }
          ]
        }
      ]
    }"#
    .as_bytes();
    let offset = TimeUs(2_000_000);
    let max_dur = TimeUs(5_000_000);
    let doc = parse_whisper_cli_json(json, offset, max_dur, "whisper-vulkan", "ggml-small")
        .expect("parse whisper -ojf");
    assert_eq!(doc.engine, "whisper-vulkan");
    assert_eq!(doc.model, "ggml-small");
    assert_eq!(doc.language, "zh");
    validate_transcript(&doc, Some(max_dur)).expect("parsed output valid");

    let words: Vec<&str> = doc.segments[0]
        .words
        .iter()
        .map(|w| w.word.as_str())
        .collect();
    assert_eq!(words, vec!["点", "击", "Deploy", "部署"]);
    assert_eq!(doc.segments[0].source[0], TimeUs(2_100_000));
    assert_eq!(
        doc.segments[0].words[2].source,
        [TimeUs(2_560_000), TimeUs(3_050_000)]
    );
    assert_strictly_monotonic(&doc, max_dur);

    let segs = transcript_to_subtitle_segments(&doc, "m_mic");
    assert!(matches!(segs[0].payload, Payload::Subtitle { .. }));
}

#[test]
fn whisper_metal_and_vulkan_engines_report_cpu_backend_when_gpu_disabled() {
    let bin = PathBuf::from("whisper-cli");
    assert_eq!(
        WhisperMetalEngine::new(WhisperCliConfig::new(bin.clone(), true)).backend_id(),
        "whisper-metal"
    );
    assert_eq!(
        WhisperMetalEngine::new(WhisperCliConfig::new(bin.clone(), false)).backend_id(),
        "whisper-cpu"
    );
    assert_eq!(
        WhisperVulkanEngine::new(WhisperCliConfig::new(bin.clone(), true)).backend_id(),
        "whisper-vulkan"
    );
    assert_eq!(
        WhisperVulkanEngine::new(WhisperCliConfig::new(bin, false)).backend_id(),
        "whisper-cpu"
    );
}
