//! Thin CLI around the xtask library.
//!
//!   cargo xtask check-guardrails [--root <path>]
//!   cargo xtask sample gen [--out <dir.lumenproj>] [--null-encoder] [--frames <n>]
//!   cargo xtask cross-ssim render --project <dir.lumenproj> --out <dir> [--seconds <n>] [--aspect <16:9|9:16|1:1>]
//!   cargo xtask cross-ssim compare --a <dir_a> --b <dir_b> [--min-ssim <f64>]
//!
//! Exit code is non-zero on any error; guardrail warnings never fail.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use xtask::cross_ssim;
use xtask::sample;
use xtask::{Severity, check_guardrails};

const DEFAULT_SAMPLE_OUT: &str = ".scratch/samples/lumen-sample.lumenproj";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("sample") => sample_command(&args[1..]),
        Some("cross-ssim") => cross_ssim_command(&args[1..]),
        Some("check-guardrails") | None => guardrails_command(&args),
        Some(other) => {
            eprintln!(
                "unknown command `{other}`; expected `check-guardrails`, `sample gen`, or `cross-ssim`"
            );
            ExitCode::from(2)
        }
    }
}

fn guardrails_command(args: &[String]) -> ExitCode {
    let root = parse_root(
        args.iter()
            .filter(|a| a.as_str() != "check-guardrails")
            .cloned(),
    );
    let findings = check_guardrails(&root);

    for f in &findings {
        let severity = match f.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        println!("{severity}: {} {}: {}", f.rule, f.path.display(), f.message);
    }

    let errors = findings
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .count();
    let warnings = findings.len() - errors;
    println!("guardrails: {errors} error(s), {warnings} warning(s)");

    if errors == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// `--root <path>` overrides the repository root; default is the parent of this
/// crate's manifest directory, which is the workspace root.
fn parse_root(args: impl Iterator<Item = String>) -> PathBuf {
    let mut root = None;
    let mut args = args;
    while let Some(arg) = args.next() {
        if arg == "--root" {
            root = args.next();
        }
    }
    root.map(PathBuf::from).unwrap_or_else(|| {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("xtask always lives inside the workspace")
            .to_path_buf()
    })
}

fn sample_command(args: &[String]) -> ExitCode {
    if args.first().map(String::as_str) != Some("gen") {
        eprintln!(
            "usage: cargo xtask sample gen [--out <dir.lumenproj>] [--null-encoder] [--frames <n>]"
        );
        return ExitCode::from(2);
    }
    let mut out = PathBuf::from(DEFAULT_SAMPLE_OUT);
    let mut null_encoder = false;
    let mut frames: Option<u32> = None;
    let mut rest = args[1..].iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--out" => match rest.next() {
                Some(value) => out = PathBuf::from(value),
                None => return flag_error("--out needs a path"),
            },
            "--null-encoder" => null_encoder = true,
            "--frames" => match rest
                .next()
                .and_then(|v| v.parse::<u32>().ok())
                .filter(|n| *n > 0)
            {
                Some(n) => frames = Some(n),
                None => return flag_error("--frames needs a positive integer"),
            },
            other => return flag_error(&format!("unknown flag `{other}`")),
        }
    }

    let (screen_frames, camera_frames) = match frames {
        Some(n) => (n, n.div_ceil(2)),
        None => sample::package::full_frame_counts(),
    };
    let video_label = if null_encoder {
        "null"
    } else if cfg!(target_os = "macos") {
        "videotoolbox-h264"
    } else {
        "mf-h264-baseline-sinkwriter"
    };

    let result = if null_encoder {
        sample::package::generate(
            &out,
            screen_frames,
            camera_frames,
            &|_, config| Box::new(lumen_media::NullEncoder::new(config)),
            video_label,
        )
    } else {
        #[cfg(any(windows, target_os = "macos"))]
        {
            sample::package::generate(
                &out,
                screen_frames,
                camera_frames,
                &|path, config| {
                    lumen_media::open_video_encoder(path, config, None)
                        .expect("native OS H.264 encoder")
                },
                video_label,
            )
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            eprintln!("no OS encoder available on this platform; use --null-encoder");
            return ExitCode::from(3);
        }
    };

    match result {
        Ok(manifest) => {
            println!(
                "screen: {screen_frames} frames, camera: {camera_frames} frames ({video_label})"
            );
            println!("wrote {}", out.display());
            println!(
                "verified: {} files hashed by {} {}",
                manifest.files.len(),
                manifest.generator.name,
                manifest.generator.version
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("sample gen failed: {e}");
            ExitCode::FAILURE
        }
    }
}

fn flag_error(message: &str) -> ExitCode {
    eprintln!("{message}");
    eprintln!(
        "usage: cargo xtask sample gen [--out <dir.lumenproj>] [--null-encoder] [--frames <n>]"
    );
    ExitCode::from(2)
}

fn cross_ssim_command(args: &[String]) -> ExitCode {
    match args.first().map(String::as_str) {
        Some("render") => cross_ssim_render(&args[1..]),
        Some("compare") => cross_ssim_compare(&args[1..]),
        _ => {
            eprintln!(
                "usage:\n  cargo xtask cross-ssim render --project <dir.lumenproj> --out <dir> [--seconds <n>] [--aspect <16:9|9:16|1:1>]\n  cargo xtask cross-ssim compare --a <dir_a> --b <dir_b> [--min-ssim <f64>]"
            );
            ExitCode::from(2)
        }
    }
}

fn cross_ssim_render(args: &[String]) -> ExitCode {
    let mut project: Option<PathBuf> = None;
    let mut out: Option<PathBuf> = None;
    let mut seconds: i64 = 2;
    let mut aspect: Option<&str> = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--project" => project = rest.next().map(PathBuf::from),
            "--out" => out = rest.next().map(PathBuf::from),
            "--seconds" => match rest.next().and_then(|v| v.parse::<i64>().ok()) {
                Some(s) if s > 0 => seconds = s,
                _ => {
                    eprintln!("--seconds needs a positive integer");
                    return ExitCode::from(2);
                }
            },
            "--aspect" => match rest.next() {
                Some(value) => aspect = Some(value.as_str()),
                None => {
                    eprintln!("--aspect needs a value (16:9, 9:16, or 1:1)");
                    return ExitCode::from(2);
                }
            },
            other => {
                eprintln!("unknown flag `{other}`");
                return ExitCode::from(2);
            }
        }
    }
    let (Some(project), Some(out)) = (project, out) else {
        eprintln!("--project and --out are required");
        return ExitCode::from(2);
    };
    match cross_ssim::render_golden_pack_with_aspect(
        &project,
        &out,
        seconds,
        cross_ssim::DEFAULT_SAMPLE_FRAMES,
        aspect,
    ) {
        Ok(report) => {
            let man = &report.manifest;
            let fps = if report.wall_secs > 0.0 {
                report.frames_exported as f64 / report.wall_secs
            } else {
                0.0
            };
            let t = &report.timings;
            println!(
                "cross-ssim rendered {} frames ({}x{}, {} / {}) -> {}",
                man.frames.len(),
                man.width,
                man.height,
                man.platform,
                man.encoder_backend,
                out.display()
            );
            println!(
                "export: frames={} wall_secs={:.2} fps={:.2} ssim_frame0={:.5} timings=(setup={:.2}s decode={:.2}s gpu={:.2}s encode={:.2}s finalize={:.2}s ssim={:.2}s)",
                report.frames_exported,
                report.wall_secs,
                fps,
                report.ssim_frame0,
                t.setup_secs,
                t.decode_active_secs,
                t.gpu_active_secs,
                t.encode_active_secs,
                t.finalize_secs,
                t.ssim_secs
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("cross-ssim render failed: {e}");
            ExitCode::FAILURE
        }
    }
}

fn cross_ssim_compare(args: &[String]) -> ExitCode {
    let mut dir_a: Option<PathBuf> = None;
    let mut dir_b: Option<PathBuf> = None;
    let mut min_ssim: f64 = cross_ssim::DEFAULT_MIN_SSIM;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--a" => dir_a = rest.next().map(PathBuf::from),
            "--b" => dir_b = rest.next().map(PathBuf::from),
            "--min-ssim" => match rest.next().and_then(|v| v.parse::<f64>().ok()) {
                Some(v) if (0.0..=1.0).contains(&v) => min_ssim = v,
                _ => {
                    eprintln!("--min-ssim must be in [0.0, 1.0]");
                    return ExitCode::from(2);
                }
            },
            other => {
                eprintln!("unknown flag `{other}`");
                return ExitCode::from(2);
            }
        }
    }
    let (Some(dir_a), Some(dir_b)) = (dir_a, dir_b) else {
        eprintln!("--a and --b are required");
        return ExitCode::from(2);
    };
    match cross_ssim::compare_golden_packs(&dir_a, &dir_b, min_ssim) {
        Ok(results) => {
            for r in &results {
                println!(
                    "frame {} ({}us): SSIM = {:.5} (>= {:.4})",
                    r.index, r.pts_us, r.ssim, min_ssim
                );
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
