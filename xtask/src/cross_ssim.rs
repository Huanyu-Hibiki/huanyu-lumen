//! Cross-platform `.lumenproj` interop & golden-frame SSIM comparison harness (M3-2).
//!
//! `render_golden_pack` verifies a `.lumenproj` via [`ProjectPackage::open_and_verify`],
//! exports a deterministic prefix through the platform's native hardware encoder,
//! decodes sampled luma frames, and writes `.y8` planes + `manifest.json`.
//! `compare_golden_packs` compares two packs (e.g. Windows vs macOS) with [`lumen_media::ssim`].

use std::path::Path;
use std::time::Instant;

use lumen_export::export_audio::ExportStageTimings;
use lumen_ir::{
    ApplyPolicy, Command, DirProjectStore, EditorSession, ProjectIr, ProjectPackage, SegmentAnchor,
    TimeUs, TrackKind, Transaction, VALID_CANVAS_ASPECTS, timeline_duration,
};
use lumen_media::open_decoder;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const DEFAULT_MIN_SSIM: f64 = 0.99;
pub const DEFAULT_SAMPLE_FRAMES: &[usize] = &[0, 30, 90];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GoldenFrameEntry {
    pub index: usize,
    pub pts_us: i64,
    pub file: String,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CrossSsimManifest {
    pub platform: String,
    pub encoder_backend: String,
    pub width: u32,
    pub height: u32,
    pub frames: Vec<GoldenFrameEntry>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FrameSsimResult {
    pub index: usize,
    pub pts_us: i64,
    pub ssim: f64,
}

#[derive(Debug, Clone)]
pub struct GoldenRenderReport {
    pub manifest: CrossSsimManifest,
    pub frames_exported: usize,
    pub wall_secs: f64,
    pub ssim_frame0: f64,
    pub timings: ExportStageTimings,
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    let digest = h.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Trims media-anchored tracks (`MainVideo`, `Audio`, `Camera`) to `max_dur_us`
/// while preserving `SourceAnchor`-derived tracks (`Zoom`, `Subtitle`, `Step`, `Annotation`).
pub fn trim_ir_to_duration(ir: &ProjectIr, max_dur_us: i64) -> ProjectIr {
    let cap = max_dur_us.max(1);
    let mut out = ir.clone();
    for track in &mut out.tracks {
        if !matches!(
            track.kind,
            TrackKind::MainVideo | TrackKind::Audio | TrackKind::Camera
        ) {
            continue;
        }
        let mut remaining = cap;
        let mut kept = Vec::new();
        for mut seg in std::mem::take(&mut track.segments) {
            if remaining <= 0 {
                break;
            }
            if let SegmentAnchor::Media {
                ref mut source,
                speed,
                ..
            } = seg.anchor
            {
                let spd = if speed.is_finite() && speed > 0.0 {
                    speed
                } else {
                    1.0
                };
                let src_len = (source[1].0 - source[0].0).max(0);
                let tl_len = ((src_len as f64) / spd).round() as i64;
                if tl_len > remaining {
                    let keep_src = ((remaining as f64) * spd).round() as i64;
                    source[1] = TimeUs(source[0].0.saturating_add(keep_src.max(1)));
                    remaining = 0;
                } else {
                    remaining = remaining.saturating_sub(tl_len);
                }
            }
            kept.push(seg);
        }
        track.segments = kept;
    }
    out
}

fn apply_aspect_override(ir: ProjectIr, aspect: &str) -> Result<ProjectIr, String> {
    if !VALID_CANVAS_ASPECTS.contains(&aspect) {
        return Err(format!(
            "invalid aspect `{aspect}`; expected one of: {}",
            VALID_CANVAS_ASPECTS.join(", ")
        ));
    }
    let mut session = EditorSession::new(ir);
    session
        .commit(Transaction {
            policy: ApplyPolicy::Proposal,
            expected_project: None,
            expected_context: None,
            summary: "set_canvas_layout".into(),
            commands: vec![Command::SetCanvasLayout {
                aspect: aspect.to_owned(),
                framing_mode: None,
            }],
        })
        .map_err(|e| format!("stage SetCanvasLayout({aspect}): {e}"))?;
    session
        .accept_proposal()
        .map_err(|e| format!("accept SetCanvasLayout({aspect}): {e}"))?;
    Ok(session.ir().clone())
}

/// Verifies `project_dir`, exports up to `seconds` via the native hardware encoder,
/// and saves sampled decoded luma `.y8` planes + `manifest.json` under `out_dir`.
pub fn render_golden_pack(
    project_dir: &Path,
    out_dir: &Path,
    seconds: i64,
    sample_indices: &[usize],
) -> Result<CrossSsimManifest, String> {
    render_golden_pack_with_aspect(project_dir, out_dir, seconds, sample_indices, None)
        .map(|r| r.manifest)
}

/// Like [`render_golden_pack`], optionally overriding the canvas layout via
/// `Command::SetCanvasLayout` in memory and returning export timing telemetry.
pub fn render_golden_pack_with_aspect(
    project_dir: &Path,
    out_dir: &Path,
    seconds: i64,
    sample_indices: &[usize],
    aspect: Option<&str>,
) -> Result<GoldenRenderReport, String> {
    if let Some(a) = aspect {
        if !VALID_CANVAS_ASPECTS.contains(&a) {
            return Err(format!(
                "invalid aspect `{a}`; expected one of: {}",
                VALID_CANVAS_ASPECTS.join(", ")
            ));
        }
    }
    let store = DirProjectStore::open(project_dir);
    let pkg = ProjectPackage::open_and_verify(&store)
        .map_err(|e| format!("open_and_verify {}: {e}", project_dir.display()))?;
    let full_dur = timeline_duration(&pkg.project.ir).0.max(0);
    let max_dur_us = if seconds > 0 {
        full_dur.min(seconds.saturating_mul(1_000_000))
    } else {
        full_dur
    };
    let mut trimmed = trim_ir_to_duration(&pkg.project.ir, max_dur_us);
    if let Some(a) = aspect {
        trimmed = apply_aspect_override(trimmed, a)?;
    }
    std::fs::create_dir_all(out_dir).map_err(|e| format!("create {}: {e}", out_dir.display()))?;
    let out_mp4 = out_dir.join("export.mp4");
    let export_started = Instant::now();
    let export =
        lumen_export::export_project::export_project(project_dir, &trimmed, &out_mp4, 8_000_000)
            .map_err(|e| format!("export_project: {e}"))?;
    let wall_secs = export_started.elapsed().as_secs_f64();

    let fps = trimmed.canvas.fps.max(1);
    let half_frame_us = 500_000 / i64::from(fps);
    let pts_tol_us = half_frame_us + 2_000;
    let width = trimmed.canvas.width;
    let height = trimmed.canvas.height;
    let mut decoder = open_decoder(&out_mp4).map_err(|e| format!("open_decoder: {e}"))?;
    let mut indices: Vec<usize> = sample_indices
        .iter()
        .copied()
        .filter(|&i| i < export.frames)
        .collect();
    if indices.is_empty() && export.frames > 0 {
        indices.push(0);
    }
    indices.sort_unstable();
    indices.dedup();

    // Walk sequentially from frame 0 instead of calling `seek_and_read(pts_us)`
    // directly: Windows `WinMfDecoder::seek_and_read` quantizes seeks to 1 s
    // GOP keyframes, which would otherwise decode frame 0 for 0.5 s and frame 60
    // for 1.5 s while macOS decodes the exact target frames.
    let mut current = if !indices.is_empty() {
        Some(
            decoder
                .seek_and_read(0)
                .map_err(|e| format!("decode initial frame 0: {e}"))?,
        )
    } else {
        None
    };

    let mut entries = Vec::with_capacity(indices.len());
    for idx in indices {
        let pts_us = (idx as i64 * 1_000_000) / i64::from(fps);
        while let Some(prev) = &current {
            if prev.pts_us >= pts_us - half_frame_us {
                break;
            }
            let prev_pts = prev.pts_us;
            match decoder.read_sequential() {
                Ok(Some(next)) => {
                    if next.pts_us <= prev_pts {
                        break;
                    }
                    current = Some(next);
                }
                Ok(None) => {
                    return Err(format!(
                        "EOF before frame {idx} ({pts_us}us); last decoded pts={}us",
                        prev_pts
                    ));
                }
                Err(e) => return Err(format!("read_sequential toward frame {idx}: {e}")),
            }
        }
        let decoded = current
            .as_ref()
            .ok_or_else(|| format!("missing decoded frame {idx} ({pts_us}us)"))?;
        if (decoded.pts_us - pts_us).abs() > pts_tol_us {
            return Err(format!(
                "frame {idx} PTS drift: requested {pts_us}us, decoded {}us (tol {pts_tol_us}us)",
                decoded.pts_us
            ));
        }
        if decoded.width != width || decoded.height != height {
            return Err(format!(
                "decoded frame {idx} dims {}x{} != canvas {width}x{height}",
                decoded.width, decoded.height
            ));
        }
        let mut luma = Vec::with_capacity((width as usize) * (height as usize));
        for row in 0..height as usize {
            let start = row * decoded.y_stride as usize;
            let end = start + width as usize;
            let slice = decoded
                .y
                .get(start..end)
                .ok_or_else(|| format!("truncated Y plane at row {row}"))?;
            luma.extend_from_slice(slice);
        }
        let file = format!("frame-{idx:04}.y8");
        let sha256 = sha256_hex(&luma);
        std::fs::write(out_dir.join(&file), &luma).map_err(|e| format!("write {file}: {e}"))?;
        entries.push(GoldenFrameEntry {
            index: idx,
            pts_us: decoded.pts_us,
            file,
            sha256,
        });
    }

    let manifest = CrossSsimManifest {
        platform: std::env::consts::OS.to_owned(),
        encoder_backend: export.encoder_backend,
        width,
        height,
        frames: entries,
    };
    let json = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    std::fs::write(out_dir.join("manifest.json"), json)
        .map_err(|e| format!("write manifest.json: {e}"))?;
    Ok(GoldenRenderReport {
        manifest,
        frames_exported: export.frames,
        wall_secs,
        ssim_frame0: export.ssim_frame0,
        timings: export.timings,
    })
}

fn load_luma_verified(
    dir: &Path,
    entry: &GoldenFrameEntry,
    expected_len: usize,
) -> Result<Vec<f32>, String> {
    let bytes = std::fs::read(dir.join(&entry.file))
        .map_err(|e| format!("read {}: {e}", dir.join(&entry.file).display()))?;
    if bytes.len() != expected_len {
        return Err(format!(
            "{}: byte len {} != expected {expected_len}",
            entry.file,
            bytes.len()
        ));
    }
    let got_hash = sha256_hex(&bytes);
    if got_hash != entry.sha256 {
        return Err(format!(
            "{}: sha256 mismatch (expected {}, got {got_hash})",
            entry.file, entry.sha256
        ));
    }
    Ok(bytes.into_iter().map(f32::from).collect())
}

/// Compares two rendered golden packs frame-by-frame and enforces `ssim >= min_ssim`.
pub fn compare_golden_packs(
    dir_a: &Path,
    dir_b: &Path,
    min_ssim: f64,
) -> Result<Vec<FrameSsimResult>, String> {
    let man_a: CrossSsimManifest = serde_json::from_slice(
        &std::fs::read(dir_a.join("manifest.json"))
            .map_err(|e| format!("read {}: {e}", dir_a.join("manifest.json").display()))?,
    )
    .map_err(|e| format!("parse manifest A: {e}"))?;
    let man_b: CrossSsimManifest = serde_json::from_slice(
        &std::fs::read(dir_b.join("manifest.json"))
            .map_err(|e| format!("read {}: {e}", dir_b.join("manifest.json").display()))?,
    )
    .map_err(|e| format!("parse manifest B: {e}"))?;

    if man_a.width != man_b.width || man_a.height != man_b.height {
        return Err(format!(
            "dimension mismatch: A={}x{} vs B={}x{}",
            man_a.width, man_a.height, man_b.width, man_b.height
        ));
    }
    if man_a.frames.is_empty() || man_a.frames.len() != man_b.frames.len() {
        return Err(format!(
            "frame count mismatch: A={} vs B={}",
            man_a.frames.len(),
            man_b.frames.len()
        ));
    }

    let expected_len = (man_a.width as usize) * (man_a.height as usize);
    let mut results = Vec::with_capacity(man_a.frames.len());
    let mut failures = Vec::new();
    for (fa, fb) in man_a.frames.iter().zip(man_b.frames.iter()) {
        if fa.index != fb.index {
            return Err(format!(
                "frame index mismatch: A={} vs B={}",
                fa.index, fb.index
            ));
        }
        let la = load_luma_verified(dir_a, fa, expected_len)?;
        let lb = load_luma_verified(dir_b, fb, expected_len)?;
        let score = lumen_media::ssim(&la, &lb, man_a.width as usize, man_a.height as usize)
            .map_err(|e| format!("ssim frame {}: {e}", fa.index))?;
        if score < min_ssim {
            failures.push(format!(
                "frame {} ({}us): SSIM {:.5} < {:.5}",
                fa.index, fa.pts_us, score, min_ssim
            ));
        }
        results.push(FrameSsimResult {
            index: fa.index,
            pts_us: fa.pts_us,
            ssim: score,
        });
    }
    if !failures.is_empty() {
        return Err(format!(
            "cross-platform SSIM gate failed ({} vs {}): {}",
            man_a.platform,
            man_b.platform,
            failures.join("; ")
        ));
    }
    Ok(results)
}
