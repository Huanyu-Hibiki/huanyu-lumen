//! Strict-LGPL palette-optimized GIF export seam (M4 slice ④, ADR-0005).
//!
//! Uses an external dynamic FFmpeg binary only after validating `-buildconf`
//! through [`crate::remux::verify_lgpl_buildconf`] (zero GPL/nonfree/x264/x265).

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::remux::{RemuxError, verify_lgpl_buildconf};

/// Parameters for two-pass palette-optimized GIF export.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GifExportConfig {
    pub fps: u32,
    pub width: u32,
}

impl Default for GifExportConfig {
    fn default() -> Self {
        Self {
            fps: 15,
            width: 960,
        }
    }
}

/// Locates an optional external FFmpeg binary:
/// 1. `LUMEN_FFMPEG_BIN` env var (if set and pointing to a file)
/// 2. `third_party/ffmpeg/bin/ffmpeg(.exe)` relative to cwd
/// 3. `ffmpeg` on `PATH`
pub fn resolve_lgpl_ffmpeg_binary() -> Option<PathBuf> {
    if let Some(raw) = std::env::var_os("LUMEN_FFMPEG_BIN") {
        let candidate = PathBuf::from(raw);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let exe_name = if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };
    let vendored = Path::new("third_party/ffmpeg/bin").join(exe_name);
    if vendored.is_file() {
        return Some(vendored);
    }
    find_in_path(exe_name)
}

fn find_in_path(exe_name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(exe_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Builds FFmpeg CLI arguments for a single-graph `palettegen`/`paletteuse` GIF.
pub fn build_palette_gif_args(
    input_mp4: &Path,
    out_gif: &Path,
    cfg: GifExportConfig,
) -> Result<Vec<String>, RemuxError> {
    if cfg.fps == 0 || cfg.width == 0 {
        return Err(RemuxError::Ffmpeg(format!(
            "invalid GIF config: fps={} width={} (both must be > 0)",
            cfg.fps, cfg.width
        )));
    }
    let vf = format!(
        "fps={},scale={}:-1:flags=lanczos,split[s0][s1];[s0]palettegen=stats_mode=diff[p];[s1][p]paletteuse=dither=bayer:bayer_scale=5",
        cfg.fps, cfg.width
    );
    Ok(vec![
        "-y".into(),
        "-i".into(),
        input_mp4.to_string_lossy().into_owned(),
        "-vf".into(),
        vf,
        "-loop".into(),
        "0".into(),
        out_gif.to_string_lossy().into_owned(),
    ])
}

fn temp_gif_path(out: &Path) -> PathBuf {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let stem = out.file_stem().and_then(|s| s.to_str()).unwrap_or("output");
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    out.with_file_name(format!("{stem}.ffgif-{}-{seq}.gif", std::process::id()))
}

/// Optional strict-LGPL external FFmpeg palette GIF exporter.
pub struct LgplFfmpegGifExporter {
    binary: PathBuf,
}

impl LgplFfmpegGifExporter {
    pub fn new(binary: impl Into<PathBuf>) -> Self {
        Self {
            binary: binary.into(),
        }
    }

    pub fn binary(&self) -> &Path {
        &self.binary
    }

    /// Validates `-buildconf` against ADR-0005 before converting `input_mp4`
    /// to an atomic palette-optimized GIF at `out_gif`.
    pub fn export_gif(
        &self,
        input_mp4: &Path,
        out_gif: &Path,
        cfg: GifExportConfig,
    ) -> Result<PathBuf, RemuxError> {
        let args = build_palette_gif_args(input_mp4, out_gif, cfg)?;
        let conf = Command::new(&self.binary).arg("-buildconf").output()?;
        if !conf.status.success() {
            return Err(RemuxError::Ffmpeg(format!(
                "buildconf failed: {}",
                String::from_utf8_lossy(&conf.stderr)
            )));
        }
        let conf_text = format!(
            "{}\n{}",
            String::from_utf8_lossy(&conf.stdout),
            String::from_utf8_lossy(&conf.stderr)
        );
        verify_lgpl_buildconf(&conf_text)?;

        if let Some(parent) = out_gif.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = temp_gif_path(out_gif);
        let mut tmp_args = args;
        if let Some(last) = tmp_args.last_mut() {
            *last = tmp.to_string_lossy().into_owned();
        }
        let run = Command::new(&self.binary).args(&tmp_args).output();
        let output = match run {
            Ok(o) => o,
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                return Err(RemuxError::Io(e));
            }
        };
        if !output.status.success() {
            let _ = std::fs::remove_file(&tmp);
            return Err(RemuxError::Ffmpeg(
                String::from_utf8_lossy(&output.stderr).into_owned(),
            ));
        }
        if let Err(e) = std::fs::rename(&tmp, out_gif) {
            let _ = std::fs::remove_file(&tmp);
            return Err(RemuxError::Io(e));
        }
        Ok(out_gif.to_path_buf())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_palette_gif_filtergraph() {
        let args = build_palette_gif_args(
            Path::new("in.mp4"),
            Path::new("out.gif"),
            GifExportConfig::default(),
        )
        .expect("valid args");
        assert_eq!(args.first().map(String::as_str), Some("-y"));
        assert_eq!(args.last().map(String::as_str), Some("out.gif"));
        let vf = args
            .iter()
            .find(|a| a.contains("palettegen"))
            .expect("palettegen filter");
        assert!(vf.contains("fps=15,scale=960:-1:flags=lanczos"));
        assert!(vf.contains("paletteuse=dither=bayer:bayer_scale=5"));
    }

    #[test]
    fn rejects_zero_gif_fps_or_width() {
        assert!(
            build_palette_gif_args(
                Path::new("a.mp4"),
                Path::new("b.gif"),
                GifExportConfig { fps: 0, width: 640 }
            )
            .is_err()
        );
        assert!(
            build_palette_gif_args(
                Path::new("a.mp4"),
                Path::new("b.gif"),
                GifExportConfig { fps: 12, width: 0 }
            )
            .is_err()
        );
    }

    #[test]
    fn lgpl_gate_applies_before_gif_export() {
        let bad = "--enable-shared\n--enable-gpl\n";
        assert!(matches!(
            verify_lgpl_buildconf(bad),
            Err(RemuxError::NonLgplFfmpeg {
                token: "--enable-gpl"
            })
        ));
    }
}
