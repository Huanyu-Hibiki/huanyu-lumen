//! Contract tests for post-recording idle OCR vocabulary enrichment
//! (M3-1 slice ⑥): offline L1 calibration integration + real Windows WinRT OCR.

#![cfg(any(windows, target_os = "macos"))]

use lumen_capture::{
    CaptureError, FinalizeInput, OcrEngineSeam, SEGMENTS_SUBDIR, SegmentWriterConfig,
    SegmentedScreenWriter, enrich_package_with_ocr, extract_ocr_vocabulary, finalize_recording,
    native_encoder_factory,
};
use lumen_ir::{
    AnchorKind, DirProjectStore, ProjectPackage, Segment, SegmentAnchor, SourceAnchor, TimeUs,
    WordSpan, calibrate_subtitles, parse_semantic_vocabulary,
};
use lumen_media::{EncoderConfig, open_default_remuxer};

struct FakeOcrEngine;

impl OcrEngineSeam for FakeOcrEngine {
    fn recognize_gray8(
        &self,
        width: u32,
        height: u32,
        gray: &[u8],
    ) -> Result<Vec<String>, CaptureError> {
        assert_eq!(gray.len(), (width * height) as usize);
        Ok(vec![
            "画 中 画 | 导 出".into(),
            "TypeScript Settings".into(),
        ])
    }
}

fn solid_nv12(width: usize, height: usize, luma: u8) -> Vec<u8> {
    let y_len = width * height;
    let mut buf = vec![128_u8; y_len * 3 / 2];
    buf[..y_len].fill(luma);
    buf
}

fn build_finalized_sample(root: &std::path::Path) {
    let cfg = SegmentWriterConfig {
        segments_dir: root.join(SEGMENTS_SUBDIR),
        encoder: EncoderConfig {
            width: 320,
            height: 240,
            fps: 30,
            bitrate_bps: 1_000_000,
        },
        segment_duration_us: 1_000_000,
    };
    let mut writer = SegmentedScreenWriter::new(cfg, native_encoder_factory()).unwrap();
    for _ in 0..30 {
        writer.write_frame(&solid_nv12(320, 240, 120)).unwrap();
    }
    let summary = writer.finish().unwrap();
    std::fs::create_dir_all(root.join("telemetry")).unwrap();
    std::fs::write(
        root.join("telemetry/input.jsonl"),
        concat!(
            r#"{"button":"left","kind":"down","t_us":500000,"u":0.5,"v":0.5}"#,
            "\n"
        ),
    )
    .unwrap();
    std::fs::write(
        root.join("telemetry/semantic.jsonl"),
        concat!(
            r#"{"click_id":"clk_0","container":null,"element":null,"t_us":500000,"tier":"unnamed","trigger":"click","u":0.5,"v":0.5,"vocabulary":[],"window":{"name":"Demo","rect":[0.0,0.0,1.0,1.0]}}"#,
            "\n"
        ),
    )
    .unwrap();
    finalize_recording(
        &FinalizeInput {
            project_root: root.to_path_buf(),
            project_id: "ocr-contract".into(),
            width: 320,
            height: 240,
            fps: 30,
            screen_origin_us: 0,
            encoder_backend: summary.backend_label.unwrap_or_else(|| "mf".into()),
            segments: summary.committed,
            camera: None,
            mic: None,
            system_audio: None,
        },
        open_default_remuxer().unwrap().as_ref(),
    )
    .expect("finalize succeeds");
}

#[test]
fn ocr_enrichment_updates_semantic_manifest_and_feeds_l1_calibration() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    build_finalized_sample(root);

    let report = enrich_package_with_ocr(root, &FakeOcrEngine, 4, &|| true)
        .expect("ocr enrich")
        .expect("not superseded");
    assert!(report.frames_sampled >= 1);
    assert!(report.entries_added >= 1);
    assert!(report.terms_added >= 3);

    let store = DirProjectStore::open(root);
    ProjectPackage::open_and_verify(&store).expect("verified after ocr enrich");

    let sem_bytes = std::fs::read(root.join("telemetry/semantic.jsonl")).unwrap();
    let first_ocr_count = std::str::from_utf8(&sem_bytes)
        .unwrap()
        .lines()
        .filter(|l| l.contains("\"ocr_idle\""))
        .count();
    assert_eq!(first_ocr_count, report.entries_added);

    let vocab = parse_semantic_vocabulary(&sem_bytes);
    let cue = Segment {
        id: "sub_1".into(),
        anchor: SegmentAnchor::Derived {
            anchor: SourceAnchor {
                kind: AnchorKind::Source,
                material_id: "m_mic".into(),
                source: [TimeUs(100_000), TimeUs(900_000)],
            },
        },
        payload: lumen_ir::Payload::Subtitle {
            text: "话中话 typeskript".into(),
            words: vec![
                WordSpan {
                    word: "话中话".into(),
                    source: [TimeUs(100_000), TimeUs(450_000)],
                    confidence: 0.65,
                    corrected_from: None,
                },
                WordSpan {
                    word: "typeskript".into(),
                    source: [TimeUs(450_000), TimeUs(900_000)],
                    confidence: 0.60,
                    corrected_from: None,
                },
            ],
        },
    };
    let calibrated = calibrate_subtitles(&[cue], &vocab);
    assert!(
        calibrated
            .changes
            .iter()
            .any(|c| c.original == "话中话" && c.replacement == "画中画"),
        "expected CJK calibration in {:?}",
        calibrated.changes
    );
    assert!(
        calibrated
            .changes
            .iter()
            .any(|c| c.original == "typeskript" && c.replacement == "TypeScript"),
        "expected Latin calibration in {:?}",
        calibrated.changes
    );

    // Re-running enrichment must be idempotent (replace prior ocr_idle rows).
    enrich_package_with_ocr(root, &FakeOcrEngine, 4, &|| true).expect("second enrich");
    let sem_after = std::fs::read_to_string(root.join("telemetry/semantic.jsonl")).unwrap();
    let second_ocr_count = sem_after
        .lines()
        .filter(|l| l.contains("\"ocr_idle\""))
        .count();
    assert_eq!(second_ocr_count, first_ocr_count);
    ProjectPackage::open_and_verify(&store).expect("verified after idempotent rerun");
}

#[cfg(windows)]
fn render_text_gray8(width: i32, height: i32, text: &str) -> Vec<u8> {
    use windows::Win32::Foundation::{COLORREF, RECT};
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, CreateFontW,
        CreateSolidBrush, DIB_RGB_COLORS, DeleteDC, DeleteObject, FillRect, GdiFlush, SelectObject,
        SetBkColor, SetTextColor, TextOutW,
    };
    use windows::core::PCWSTR;
    unsafe {
        let dc = CreateCompatibleDC(None);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let bmp = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            .expect("CreateDIBSection");
        let old_bmp = SelectObject(dc, bmp.into());
        let white = CreateSolidBrush(COLORREF(0x00FF_FFFF));
        let rect = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        };
        let _ = FillRect(dc, &rect, white);
        let face: Vec<u16> = "Segoe UI\0".encode_utf16().collect();
        let font = CreateFontW(
            -48,
            0,
            0,
            0,
            700,
            0,
            0,
            0,
            windows::Win32::Graphics::Gdi::FONT_CHARSET(0),
            windows::Win32::Graphics::Gdi::FONT_OUTPUT_PRECISION(0),
            windows::Win32::Graphics::Gdi::FONT_CLIP_PRECISION(0),
            windows::Win32::Graphics::Gdi::FONT_QUALITY(0),
            0,
            PCWSTR(face.as_ptr()),
        );
        let old_font = SelectObject(dc, font.into());
        SetBkColor(dc, COLORREF(0x00FF_FFFF));
        SetTextColor(dc, COLORREF(0x0000_0000));
        let wide: Vec<u16> = text.encode_utf16().collect();
        let _ = TextOutW(dc, 36, 48, &wide);
        let _ = GdiFlush();

        let pixels = std::slice::from_raw_parts(bits as *const u8, (width * height * 4) as usize);
        let gray: Vec<u8> = pixels.chunks_exact(4).map(|px| px[1]).collect();

        SelectObject(dc, old_font);
        SelectObject(dc, old_bmp);
        let _ = DeleteObject(font.into());
        let _ = DeleteObject(white.into());
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(dc);
        gray
    }
}

#[cfg(windows)]
#[test]
fn winrt_ocr_recognizes_rendered_text_on_windows() {
    let engine = match lumen_capture::WinRtOcrEngine::new() {
        Ok(e) => e,
        Err(e) => {
            eprintln!("[ocr-test] skipping WinRT OCR check: {e}");
            return;
        }
    };
    let gray = render_text_gray8(640, 160, "SETTINGS EXPORT");
    let lines = engine
        .recognize_gray8(640, 160, &gray)
        .expect("WinRT RecognizeAsync");
    let vocab = extract_ocr_vocabulary(&lines);
    let lower: Vec<String> = vocab.iter().map(|s| s.to_ascii_lowercase()).collect();
    assert!(
        lower
            .iter()
            .any(|w| w.contains("settings") || w.contains("export")),
        "expected SETTINGS or EXPORT in WinRT OCR output: lines={lines:?}, vocab={vocab:?}"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn vision_ocr_recognizes_rendered_cjk_and_latin_text_on_macos() {
    let engine = lumen_capture::MacVisionOcrEngine;
    let Ok(gray) = lumen_capture::render_text_gray8_macos(900, 180, "设置 SETTINGS 导出 EXPORT")
    else {
        eprintln!("[skip] vision_ocr: CoreText rendering unavailable in this session");
        return;
    };
    let Ok(lines) = engine.recognize_gray8(900, 180, &gray) else {
        eprintln!("[skip] vision_ocr: Vision OCR unavailable in this session");
        return;
    };
    let vocab = extract_ocr_vocabulary(&lines);
    let lower: Vec<String> = vocab.iter().map(|s| s.to_ascii_lowercase()).collect();
    assert!(
        lower.iter().any(|w| w.contains("settings")) && lower.iter().any(|w| w.contains("export")),
        "expected SETTINGS and EXPORT in Vision OCR output: lines={lines:?}, vocab={vocab:?}"
    );
    assert!(
        vocab
            .iter()
            .any(|w| w.contains("设置") || w.contains("导出")),
        "expected CJK term (设置/导出) in Vision OCR output: lines={lines:?}, vocab={vocab:?}"
    );
}

/// A superseded OCR run (newer recording started, project switched) must not
/// touch the package: stale vocabulary would otherwise overwrite the manifest.
#[test]
fn superseded_ocr_run_persists_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    build_finalized_sample(root);
    let sem_before = std::fs::read(root.join("telemetry/semantic.jsonl")).unwrap();
    let manifest_before = std::fs::read(root.join("manifest.json")).unwrap();
    let result = enrich_package_with_ocr(root, &FakeOcrEngine, 4, &|| false).expect("no error");
    assert!(result.is_none(), "superseded run must report None");
    assert_eq!(
        std::fs::read(root.join("telemetry/semantic.jsonl")).unwrap(),
        sem_before
    );
    assert_eq!(
        std::fs::read(root.join("manifest.json")).unwrap(),
        manifest_before
    );
}
