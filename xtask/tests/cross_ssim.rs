//! Contract tests for `xtask::cross_ssim` (M3-2 cross-platform golden SSIM harness).

use std::path::Path;

use sha2::{Digest, Sha256};
use xtask::cross_ssim::{
    CrossSsimManifest, GoldenFrameEntry, compare_golden_packs, trim_ir_to_duration,
};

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

fn write_pack(dir: &Path, platform: &str, width: u32, height: u32, frames: &[(usize, Vec<u8>)]) {
    std::fs::create_dir_all(dir).unwrap();
    let mut entries = Vec::new();
    for (idx, luma) in frames {
        let file = format!("frame-{idx:04}.y8");
        std::fs::write(dir.join(&file), luma).unwrap();
        entries.push(GoldenFrameEntry {
            index: *idx,
            pts_us: (*idx as i64 * 1_000_000) / 60,
            file,
            sha256: sha256_hex(luma),
        });
    }
    let man = CrossSsimManifest {
        platform: platform.into(),
        encoder_backend: "stub".into(),
        width,
        height,
        frames: entries,
    };
    std::fs::write(
        dir.join("manifest.json"),
        serde_json::to_vec_pretty(&man).unwrap(),
    )
    .unwrap();
}

fn gradient_frame(width: u32, height: u32, offset: u8) -> Vec<u8> {
    let mut buf = Vec::with_capacity((width * height) as usize);
    for y in 0..height {
        for x in 0..width {
            let v = (((x * 3 + y * 5) % 200) as u8).saturating_add(offset);
            buf.push(v);
        }
    }
    buf
}

#[test]
fn compare_passes_identical_and_rejects_divergent_packs() {
    let tmp = tempfile::tempdir().unwrap();
    let dir_win = tmp.path().join("win");
    let dir_mac = tmp.path().join("mac");
    let dir_bad = tmp.path().join("bad");

    let f0 = gradient_frame(64, 64, 16);
    let f30 = gradient_frame(64, 64, 32);
    let f_inverted: Vec<u8> = f0.iter().map(|&b| 255 - b).collect();

    write_pack(
        &dir_win,
        "windows",
        64,
        64,
        &[(0, f0.clone()), (30, f30.clone())],
    );
    write_pack(
        &dir_mac,
        "macos",
        64,
        64,
        &[(0, f0.clone()), (30, f30.clone())],
    );
    write_pack(&dir_bad, "macos", 64, 64, &[(0, f_inverted), (30, f30)]);

    let ok = compare_golden_packs(&dir_win, &dir_mac, 0.99).expect("identical packs must pass");
    assert_eq!(ok.len(), 2);
    assert!(ok.iter().all(|r| r.ssim >= 0.999));

    let err = compare_golden_packs(&dir_win, &dir_bad, 0.99).expect_err("inverted pack must fail");
    assert!(err.contains("SSIM gate failed"), "{err}");
    assert!(err.contains("frame 0"), "{err}");
}

#[test]
fn compare_rejects_tampered_frame_hash_and_dim_mismatch() {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a");
    let b = tmp.path().join("b");
    let c = tmp.path().join("c");

    let f0 = gradient_frame(64, 64, 16);
    write_pack(&a, "windows", 64, 64, &[(0, f0.clone())]);
    write_pack(&b, "macos", 64, 64, &[(0, f0)]);
    write_pack(&c, "macos", 32, 32, &[(0, gradient_frame(32, 32, 16))]);

    // Dimension mismatch fails.
    assert!(compare_golden_packs(&a, &c, 0.99).is_err());

    // Tampered luma file fails SHA-256 verification.
    std::fs::write(b.join("frame-0000.y8"), vec![0_u8; 64 * 64]).unwrap();
    let err = compare_golden_packs(&a, &b, 0.99).expect_err("tampered hash must fail");
    assert!(err.contains("sha256 mismatch"), "{err}");
}

#[test]
fn trim_ir_to_duration_caps_media_tracks_and_keeps_derived_tracks() {
    let tmp = tempfile::tempdir().unwrap();
    let sample_dir = tmp.path().join("s.lumenproj");
    xtask::sample::package::generate(
        &sample_dir,
        4,
        2,
        &|_, cfg| Box::new(lumen_media::NullEncoder::new(cfg)),
        "null",
    )
    .unwrap();
    let store = lumen_ir::DirProjectStore::open(&sample_dir);
    let pkg = lumen_ir::ProjectPackage::open_and_verify(&store).unwrap();
    let trimmed = trim_ir_to_duration(&pkg.project.ir, 2_000_000);
    assert_eq!(lumen_ir::timeline_duration(&trimmed).0, 2_000_000);
    assert_eq!(
        trimmed
            .track(lumen_ir::TrackKind::Zoom)
            .map(|t| t.segments.len()),
        pkg.project
            .ir
            .track(lumen_ir::TrackKind::Zoom)
            .map(|t| t.segments.len()),
        "derived SourceAnchor zoom track must stay intact"
    );
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn render_golden_pack_decodes_exact_non_keyframe_timestamps() {
    let tmp = tempfile::tempdir().unwrap();
    let sample_dir = tmp.path().join("s.lumenproj");
    xtask::sample::package::generate(
        &sample_dir,
        96,
        48,
        &|path, cfg| lumen_media::open_video_encoder(path, cfg, None).expect("native encoder"),
        "native",
    )
    .unwrap();
    let out_dir = tmp.path().join("golden");
    let man = xtask::cross_ssim::render_golden_pack(&sample_dir, &out_dir, 2, &[0, 30, 90])
        .expect("render_golden_pack");
    assert_eq!(man.frames.len(), 3);
    assert!(
        man.frames[0].pts_us.abs() <= 10_000,
        "frame 0 pts: {}",
        man.frames[0].pts_us
    );
    assert!(
        (man.frames[1].pts_us - 500_000).abs() <= 10_000,
        "frame 30 must decode ~500ms, not GOP keyframe 0ms; got {}",
        man.frames[1].pts_us
    );
    assert!(
        (man.frames[2].pts_us - 1_500_000).abs() <= 10_000,
        "frame 90 must decode ~1500ms, not GOP keyframe 1000ms; got {}",
        man.frames[2].pts_us
    );
    assert_ne!(
        man.frames[0].sha256, man.frames[1].sha256,
        "frame 0 and frame 30 must not be identical keyframe duplicates"
    );
    assert_ne!(
        man.frames[1].sha256, man.frames[2].sha256,
        "frame 30 and frame 90 must differ"
    );
}

#[test]
fn render_with_invalid_aspect_is_rejected_by_lib_and_cli() {
    let tmp = tempfile::tempdir().unwrap();
    let sample_dir = tmp.path().join("s.lumenproj");
    xtask::sample::package::generate(
        &sample_dir,
        4,
        2,
        &|_, cfg| Box::new(lumen_media::NullEncoder::new(cfg)),
        "null",
    )
    .unwrap();
    let out_dir = tmp.path().join("golden-bad");

    let lib_err = xtask::cross_ssim::render_golden_pack_with_aspect(
        &sample_dir,
        &out_dir,
        1,
        &[0],
        Some("4:3"),
    )
    .expect_err("invalid aspect 4:3 must fail");
    assert!(
        lib_err.contains("4:3") && lib_err.contains("16:9"),
        "unexpected error: {lib_err}"
    );

    let output = std::process::Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args([
            "cross-ssim",
            "render",
            "--project",
            sample_dir.to_str().unwrap(),
            "--out",
            out_dir.to_str().unwrap(),
            "--seconds",
            "1",
            "--aspect",
            "4:3",
        ])
        .output()
        .expect("run xtask binary");
    assert!(!output.status.success(), "CLI must reject --aspect 4:3");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("4:3") && stderr.contains("9:16"),
        "CLI stderr must explain valid aspects, got: {stderr}"
    );
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn render_golden_pack_aspect_9_16_emits_portrait_and_self_compares() {
    let tmp = tempfile::tempdir().unwrap();
    let sample_dir = tmp.path().join("s.lumenproj");
    xtask::sample::package::generate(
        &sample_dir,
        96,
        48,
        &|path, cfg| lumen_media::open_video_encoder(path, cfg, None).expect("native encoder"),
        "native",
    )
    .unwrap();
    let out_dir = tmp.path().join("golden-9x16");
    let report = xtask::cross_ssim::render_golden_pack_with_aspect(
        &sample_dir,
        &out_dir,
        2,
        &[0, 30, 90],
        Some("9:16"),
    )
    .expect("render 9:16 golden pack");
    assert_eq!(report.manifest.width, 1080);
    assert_eq!(report.manifest.height, 1920);
    assert!(report.wall_secs > 0.0 && report.wall_secs.is_finite());
    assert!(
        report.ssim_frame0 >= 0.99,
        "ssim_frame0={}",
        report.ssim_frame0
    );

    let results =
        compare_golden_packs(&out_dir, &out_dir, 0.99).expect("9:16 self-compare must pass");
    assert_eq!(results.len(), 3);
    assert!(results.iter().all(|r| r.ssim >= 0.99));
}
