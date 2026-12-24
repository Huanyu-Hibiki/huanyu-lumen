//! Post-recording idle WinRT OCR vocabulary enrichment (M3-1 slice ⑥,
//! architecture §7.1/§7.2/§8).
//!
//! Samples frames around `unnamed`/`missing` clicks (plus periodic fallbacks),
//! extracts normalized CJK + Latin screen vocabulary from the NV12 luma plane,
//! appends idempotent `trigger: "ocr_idle"` rows into `telemetry/semantic.jsonl`,
//! atomically updates `manifest.json` SHA-256, and re-verifies the package.

use std::path::Path;

use lumen_ir::{
    DirProjectStore, Fingerprint, MaterialKind, ProjectIr, ProjectPackage, ProjectStore,
};
use lumen_media::open_decoder;

use crate::CaptureError;
#[cfg(windows)]
use crate::ocr_text::downsample_2x_gray8;
pub use crate::ocr_text::{
    OCR_MIN_GAP_US, OCR_PERIODIC_STEP_US, collapse_cjk_spaces, extract_ocr_vocabulary,
    luma_to_full_range_gray8, select_ocr_timestamps,
};
use crate::ocr_text::{ocr_semantic_line, strip_prior_ocr_lines};

pub const DEFAULT_OCR_MAX_SAMPLES: usize = 12;

/// Platform OCR seam operating on a tightly packed 8-bit grayscale image.
pub trait OcrEngineSeam: Send + Sync {
    /// Runs OCR on a tightly packed 8-bit grayscale image (`gray.len() == width * height`).
    fn recognize_gray8(
        &self,
        width: u32,
        height: u32,
        gray: &[u8],
    ) -> Result<Vec<String>, CaptureError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OcrEnrichReport {
    pub frames_sampled: usize,
    pub entries_added: usize,
    pub terms_added: usize,
    pub context_fingerprint: Fingerprint,
}

/// Real Windows WinRT `OcrEngine` adapter (zero new external crates).
/// Caches the recognizer on a dedicated MTA worker thread so STA callers never
/// risk apartment mismatches or unbounded blocking.
#[cfg(windows)]
pub struct WinRtOcrEngine {
    tx: std::sync::mpsc::SyncSender<OcrRequest>,
}

#[cfg(not(windows))]
#[derive(Debug, Default, Clone, Copy)]
pub struct WinRtOcrEngine;

#[cfg(windows)]
struct OcrRequest {
    width: u32,
    height: u32,
    gray: Vec<u8>,
    reply: std::sync::mpsc::SyncSender<Result<Vec<String>, CaptureError>>,
}

#[cfg(windows)]
const OCR_FRAME_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

#[cfg(windows)]
impl WinRtOcrEngine {
    /// Verifies that at least one WinRT OCR recognizer language is available
    /// and caches the engine on a dedicated MTA worker thread.
    pub fn new() -> Result<Self, CaptureError> {
        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<(), CaptureError>>(1);
        let (tx, rx) = std::sync::mpsc::sync_channel::<OcrRequest>(2);
        std::thread::Builder::new()
            .name("lumen-winrt-ocr".into())
            .spawn(move || {
                let engine = match ensure_winrt_mta().and_then(|()| try_create_ocr_engine()) {
                    Ok(e) => {
                        let _ = ready_tx.send(Ok(()));
                        e
                    }
                    Err(err) => {
                        let _ = ready_tx.send(Err(err));
                        return;
                    }
                };
                while let Ok(req) = rx.recv() {
                    let res =
                        recognize_gray8_with_engine(&engine, req.width, req.height, &req.gray);
                    let _ = req.reply.send(res);
                }
            })
            .map_err(|e| CaptureError::Os(format!("spawn WinRT OCR thread: {e}")))?;
        ready_rx
            .recv()
            .map_err(|_| CaptureError::Os("WinRT OCR worker exited before ready".into()))??;
        Ok(Self { tx })
    }
}

#[cfg(not(windows))]
impl WinRtOcrEngine {
    pub fn new() -> Result<Self, CaptureError> {
        Err(CaptureError::Os(
            "WinRT OCR unsupported on this platform".into(),
        ))
    }
}

#[cfg(windows)]
fn ensure_winrt_mta() -> Result<(), CaptureError> {
    use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
    use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
    // SAFETY: safe idempotent per-thread WinRT init; RPC_E_CHANGED_MODE means
    // the thread already chose an apartment (e.g. STA/MTA).
    let res = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    match res {
        Ok(()) => Ok(()),
        Err(e) if e.code() == RPC_E_CHANGED_MODE => Ok(()),
        Err(e) => Err(CaptureError::Os(format!("RoInitialize: {e}"))),
    }
}

#[cfg(windows)]
fn try_create_ocr_engine() -> Result<windows::Media::Ocr::OcrEngine, CaptureError> {
    use windows::Media::Ocr::OcrEngine;
    if let Ok(engine) = OcrEngine::TryCreateFromUserProfileLanguages() {
        return Ok(engine);
    }
    let langs = OcrEngine::AvailableRecognizerLanguages()
        .map_err(|e| CaptureError::Os(format!("AvailableRecognizerLanguages: {e}")))?;
    if langs.Size().unwrap_or(0) > 0 {
        let first = langs
            .GetAt(0)
            .map_err(|e| CaptureError::Os(format!("AvailableRecognizerLanguages[0]: {e}")))?;
        return OcrEngine::TryCreateFromLanguage(&first)
            .map_err(|e| CaptureError::Os(format!("TryCreateFromLanguage: {e}")));
    }
    Err(CaptureError::Os(
        "no WinRT OCR language pack available".into(),
    ))
}

#[cfg(windows)]
impl OcrEngineSeam for WinRtOcrEngine {
    fn recognize_gray8(
        &self,
        width: u32,
        height: u32,
        gray: &[u8],
    ) -> Result<Vec<String>, CaptureError> {
        let expected = (width as usize).saturating_mul(height as usize);
        if width == 0 || height == 0 || gray.len() != expected {
            return Err(CaptureError::Os(format!(
                "invalid gray8 buffer: {}x{}, len={}, expected={expected}",
                width,
                height,
                gray.len()
            )));
        }
        let (reply_tx, reply_rx) = std::sync::mpsc::sync_channel(1);
        self.tx
            .send(OcrRequest {
                width,
                height,
                gray: gray.to_vec(),
                reply: reply_tx,
            })
            .map_err(|_| CaptureError::Os("WinRT OCR worker channel closed".into()))?;
        reply_rx
            .recv_timeout(OCR_FRAME_TIMEOUT)
            .map_err(|e| CaptureError::Os(format!("WinRT OCR timeout/closed: {e}")))?
    }
}

#[cfg(windows)]
fn recognize_gray8_with_engine(
    engine: &windows::Media::Ocr::OcrEngine,
    width: u32,
    height: u32,
    gray: &[u8],
) -> Result<Vec<String>, CaptureError> {
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;
    let max_dim = OcrEngine::MaxImageDimension().unwrap_or(4096);
    let (mut w, mut h, mut owned) = (width, height, None::<Vec<u8>>);
    while w.max(h) > max_dim {
        let src = owned.as_deref().unwrap_or(gray);
        let (nw, nh, next) = downsample_2x_gray8(w, h, src);
        w = nw;
        h = nh;
        owned = Some(next);
    }
    let bytes = owned.as_deref().unwrap_or(gray);
    let writer = DataWriter::new().map_err(|e| CaptureError::Os(format!("DataWriter: {e}")))?;
    writer
        .WriteBytes(bytes)
        .map_err(|e| CaptureError::Os(format!("WriteBytes: {e}")))?;
    let ibuf = writer
        .DetachBuffer()
        .map_err(|e| CaptureError::Os(format!("DetachBuffer: {e}")))?;
    let bitmap =
        SoftwareBitmap::CreateCopyFromBuffer(&ibuf, BitmapPixelFormat::Gray8, w as i32, h as i32)
            .map_err(|e| CaptureError::Os(format!("CreateCopyFromBuffer: {e}")))?;
    let result = match engine.RecognizeAsync(&bitmap).and_then(|op| op.join()) {
        Ok(res) => res,
        Err(_) => {
            let bgra = SoftwareBitmap::Convert(&bitmap, BitmapPixelFormat::Bgra8)
                .map_err(|e| CaptureError::Os(format!("SoftwareBitmap::Convert: {e}")))?;
            engine
                .RecognizeAsync(&bgra)
                .and_then(|op| op.join())
                .map_err(|e| CaptureError::Os(format!("RecognizeAsync: {e}")))?
        }
    };
    let lines = result
        .Lines()
        .map_err(|e| CaptureError::Os(format!("OcrResult::Lines: {e}")))?;
    let count = lines.Size().unwrap_or(0);
    let mut out = Vec::with_capacity(count as usize);
    for i in 0..count {
        let line = lines
            .GetAt(i)
            .map_err(|e| CaptureError::Os(format!("Lines[{i}]: {e}")))?;
        let text = line
            .Text()
            .map_err(|e| CaptureError::Os(format!("OcrLine::Text: {e}")))?;
        let s = text.to_string_lossy();
        if !s.trim().is_empty() {
            out.push(s);
        }
    }
    Ok(out)
}

#[cfg(not(windows))]
impl OcrEngineSeam for WinRtOcrEngine {
    fn recognize_gray8(
        &self,
        _width: u32,
        _height: u32,
        _gray: &[u8],
    ) -> Result<Vec<String>, CaptureError> {
        Err(CaptureError::Os(
            "WinRT OCR unsupported on this platform".into(),
        ))
    }
}

/// Opens the platform's native OCR engine (`WinRtOcrEngine` on Windows,
/// `MacVisionOcrEngine` on macOS).
pub fn open_native_ocr_engine() -> Result<Box<dyn OcrEngineSeam>, CaptureError> {
    #[cfg(windows)]
    {
        Ok(Box::new(WinRtOcrEngine::new()?))
    }
    #[cfg(target_os = "macos")]
    {
        Ok(Box::new(crate::MacVisionOcrEngine))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Err(CaptureError::Os(
            "no native OCR engine on this platform".into(),
        ))
    }
}

/// Enriches `telemetry/semantic.jsonl` with idempotent `ocr_idle` vocabulary
/// entries, atomically updates `manifest.json`, and re-verifies the package.
pub fn enrich_package_with_ocr(
    project_root: &Path,
    engine: &dyn OcrEngineSeam,
    max_samples: usize,
    still_current: &dyn Fn() -> bool,
) -> Result<Option<OcrEnrichReport>, CaptureError> {
    let store = DirProjectStore::open(project_root);
    let pkg = ProjectPackage::open_and_verify(&store)?;
    let ir = &pkg.project.ir;
    let screen = ir
        .materials
        .values()
        .find(|m| m.kind == MaterialKind::ScreenVideo)
        .ok_or_else(|| CaptureError::Os("project has no screen_video material".into()))?;
    let screen_path = project_root.join(&screen.rel_path);
    let existing = store.read(&ir.telemetry.semantic)?;
    let timestamps = select_ocr_timestamps(&existing, screen.duration_us.0, max_samples);
    let mut dec = open_decoder(&screen_path)
        .map_err(|e| CaptureError::Os(format!("open decoder for OCR: {e}")))?;

    let mut ocr_lines = Vec::new();
    let mut frames_sampled = 0_usize;
    let mut terms_added = 0_usize;
    for t_us in timestamps {
        let frame = match dec.seek_and_read(t_us) {
            Ok(f) => f,
            Err(_) if t_us == 0 => match dec.read_sequential() {
                Ok(Some(f)) => f,
                _ => continue,
            },
            Err(_) => continue,
        };
        frames_sampled += 1;
        let gray = luma_to_full_range_gray8(&frame);
        let text_lines = match engine.recognize_gray8(frame.width, frame.height, &gray) {
            Ok(lines) => lines,
            Err(err) => {
                eprintln!("[lumen-capture] OCR frame @ {t_us}us skipped: {err}");
                continue;
            }
        };
        let vocab = extract_ocr_vocabulary(&text_lines);
        if !vocab.is_empty() {
            terms_added += vocab.len();
            ocr_lines.push(ocr_semantic_line(t_us, &vocab));
        }
    }

    let entries_added = ocr_lines.len();
    // Checked last, right before the write: a newer recording / OCR generation must win.
    if !still_current() {
        return Ok(None);
    }
    let report = enrich_tail(
        store,
        ir,
        existing,
        ocr_lines,
        entries_added,
        terms_added,
        frames_sampled,
    )?;
    Ok(Some(report))
}

fn enrich_tail(
    mut store: DirProjectStore,
    ir: &ProjectIr,
    existing: Vec<u8>,
    ocr_lines: Vec<String>,
    entries_added: usize,
    terms_added: usize,
    frames_sampled: usize,
) -> Result<OcrEnrichReport, CaptureError> {
    let mut merged = strip_prior_ocr_lines(&existing);
    merged.extend(ocr_lines);
    let mut payload = merged.join("\n");
    if !payload.is_empty() {
        payload.push('\n');
    }
    let context_fingerprint =
        ProjectPackage::persist_semantic(&mut store, &ir.telemetry.semantic, payload.as_bytes())?;
    ProjectPackage::open_and_verify(&store)?;
    Ok(OcrEnrichReport {
        frames_sampled,
        entries_added,
        terms_added,
        context_fingerprint,
    })
}
