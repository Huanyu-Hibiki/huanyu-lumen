//! Thin CLI around the xtask library.
//!
//!   cargo xtask check-guardrails [--root <path>]
//!   cargo xtask sample gen [--out <dir.lumenproj>] [--null-encoder] [--frames <n>]
//!
//! Exit code is non-zero on any error; guardrail warnings never fail.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use xtask::sample;
use xtask::{Severity, check_guardrails};

const DEFAULT_SAMPLE_OUT: &str = ".scratch/samples/lumen-sample.lumenproj";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("sample") => sample_command(&args[1..]),
        Some("check-guardrails") | None => guardrails_command(&args),
        Some(other) => {
            eprintln!("unknown command `{other}`; expected `check-guardrails` or `sample gen`");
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
        #[cfg(windows)]
        {
            sample::package::generate(
                &out,
                screen_frames,
                camera_frames,
                &|path, config| {
                    Box::new(
                        lumen_media::WinMfEncoder::create(path, config)
                            .expect("Media Foundation H.264 encoder"),
                    )
                },
                video_label,
            )
        }
        #[cfg(not(windows))]
        {
            eprintln!(
                "no OS encoder available on this platform yet (macOS VideoToolbox lands in M3-2); use --null-encoder"
            );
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
