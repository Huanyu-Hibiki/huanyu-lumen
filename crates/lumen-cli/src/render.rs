//! Headless render/export CLI commands (M2-4 slice 2): `lumen frame` composes
//! one canvas-sized PNG through the shared wgpu graph; `lumen export` writes a
//! real MP4 through the shared 3-thread GPU NV12 pipeline. Both live in
//! `lumen-export`, so the CLI composes and encodes exactly like the App
//! (预览 ≡ 导出, architecture §6.2).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use lumen_ir::{DirProjectStore, ProjectPackage};
use serde_json::json;

use crate::{CliError, CliResult, USAGE, err, map_package_error};

/// Generic argument walker: positional arguments plus `--flag <value>` pairs.
/// Unknown flags or missing values are a `USAGE` refusal.
pub(crate) fn parse_flags<'a>(
    rest: &[String],
    known: &[&'a str],
) -> Result<(Vec<String>, BTreeMap<&'a str, String>), CliError> {
    let mut positional = Vec::new();
    let mut values = BTreeMap::new();
    let mut i = 0;
    while i < rest.len() {
        let arg = rest[i].clone();
        if let Some(name) = arg.strip_prefix("--") {
            let flag = known
                .iter()
                .find(|k| **k == name)
                .ok_or_else(|| err("USAGE", USAGE))?;
            let value = rest
                .get(i + 1)
                .ok_or_else(|| err("USAGE", format!("--{name} requires a value")))?;
            if value.starts_with("--") {
                return Err(err("USAGE", format!("--{name} requires a value")));
            }
            values.insert(*flag, value.clone());
            i += 2;
        } else {
            positional.push(arg);
            i += 1;
        }
    }
    Ok((positional, values))
}

/// Loads a verified package for the read-only render/export commands.
fn open_package(proj: &str) -> Result<(PathBuf, lumen_ir::ProjectIr), CliError> {
    let root = PathBuf::from(proj);
    let store = DirProjectStore::open(&root);
    let pkg = ProjectPackage::open_and_verify(&store).map_err(map_package_error)?;
    Ok((root, pkg.project.ir))
}

/// `lumen frame <proj> --output-ms <ms> --out <png>`: composes one canvas-sized
/// frame through the shared wgpu graph (edits applied) and writes it as PNG.
pub(crate) fn cmd_frame(rest: &[String]) -> CliResult {
    let (positional, flags) = parse_flags(rest, &["output-ms", "out"])?;
    let proj = match positional.as_slice() {
        [proj] => proj,
        _ => return Err(err("USAGE", USAGE)),
    };
    let output_ms = flags
        .get("output-ms")
        .ok_or_else(|| err("USAGE", USAGE))?
        .parse::<i64>()
        .map_err(|_| {
            err(
                "INVALID_ARGUMENT",
                "--output-ms must be an integer number of milliseconds",
            )
        })?;
    let out = flags.get("out").ok_or_else(|| err("USAGE", USAGE))?;
    if output_ms < 0 {
        return Err(err("INVALID_ARGUMENT", "--output-ms must not be negative"));
    }

    let (root, ir) = open_package(proj)?;
    let timeline_us = output_ms * 1000;
    let duration_us = lumen_ir::timeline_duration(&ir).0;
    if timeline_us >= duration_us {
        return Err(err(
            "FRAME_OUT_OF_RANGE",
            format!("--output-ms {output_ms} is outside the {duration_us}us timeline"),
        ));
    }
    let rgba = lumen_export::export_project::render_frame_rgba_at(&root, &ir, timeline_us, true)
        .map_err(|e| err("RENDER_FAILED", e.to_string()))?;
    let (w, h) = (ir.canvas.width, ir.canvas.height);
    encode_rgba_png(Path::new(out), &rgba, w, h)
        .map_err(|e| err("OUTPUT_WRITE_FAILED", format!("{out}: {e}")))?;
    let bytes = std::fs::metadata(out).map(|m| m.len()).unwrap_or(0);
    Ok(json!({
        "out": out,
        "width": w,
        "height": h,
        "bytes": bytes,
        "output_us": timeline_us,
    }))
}

/// Encodes tightly packed RGBA8 (sRGB) bytes as a PNG file.
fn encode_rgba_png(path: &Path, rgba: &[u8], width: u32, height: u32) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .map_err(|e| format!("png header: {e}"))?;
    writer
        .write_image_data(rgba)
        .map_err(|e| format!("png data: {e}"))
}

/// `lumen export <proj> --out <file.mp4> [--bitrate-bps <bps>]`: exports the
/// full edited timeline through the shared 3-thread GPU NV12 pipeline.
pub(crate) fn cmd_export(rest: &[String]) -> CliResult {
    const DEFAULT_BITRATE_BPS: u32 = 24_000_000;
    let (positional, flags) = parse_flags(rest, &["out", "bitrate-bps"])?;
    let proj = match positional.as_slice() {
        [proj] => proj,
        _ => return Err(err("USAGE", USAGE)),
    };
    let out = flags.get("out").ok_or_else(|| err("USAGE", USAGE))?;
    let bitrate_bps = match flags.get("bitrate-bps") {
        Some(raw) => raw.parse::<u32>().map_err(|_| {
            err(
                "INVALID_ARGUMENT",
                "--bitrate-bps must be a positive integer",
            )
        })?,
        None => DEFAULT_BITRATE_BPS,
    };

    let (root, ir) = open_package(proj)?;
    let out_path = Path::new(out);
    let is_gif = out_path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("gif"));
    let result = if is_gif {
        lumen_export::export_project::export_project_gif(
            &root,
            &ir,
            out_path,
            lumen_export::GifExportConfig::default(),
        )
        .map_err(|e| err("EXPORT_FAILED", e.to_string()))?
    } else {
        lumen_export::export_project::export_project(&root, &ir, out_path, bitrate_bps)
            .map_err(|e| err("EXPORT_FAILED", e.to_string()))?
    };
    Ok(json!({
        "out": result.path.to_string_lossy(),
        "frames": result.frames,
        "duration_us": result.duration_us,
        "has_audio": result.has_audio,
        "ssim_frame0": result.ssim_frame0,
        "encoder_backend": result.encoder_backend,
        "timings": serde_json::to_value(&result.timings)
            .expect("ExportStageTimings serialization cannot fail"),
    }))
}
