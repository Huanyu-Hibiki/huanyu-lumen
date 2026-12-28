//! Headless render/export contract (M2-4 slice 2): `lumen frame` composes one
//! frame through the same wgpu `FrameComposer` graph the preview and export
//! use (预览 ≡ 导出), and `lumen export` writes a real MP4. Both run in the
//! CLI process with no window, on the real sample package (media must be
//! decodable, so the synthetic fixture is not enough here).

mod common;

use std::path::{Path, PathBuf};

use common::{error_code, run_lumen};

fn sample_copy(tmp: &Path) -> String {
    let root = tmp.join("sample.lumenproj");
    copy_dir(
        &PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../.scratch/samples/lumen-sample.lumenproj"
        )),
        &root,
    );
    root.to_str().unwrap().to_owned()
}

fn copy_dir(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).expect("create dst");
    for entry in std::fs::read_dir(src).expect("read src") {
        let entry = entry.expect("entry");
        let ty = entry.file_type().expect("file type");
        let target = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).expect("copy file");
        }
    }
}

#[test]
fn frame_renders_a_valid_png_of_the_composed_frame() {
    let tmp = tempfile::tempdir().unwrap();
    let proj = sample_copy(tmp.path());

    // 2.5 s: zoom z1 (source 2.2–4.0 s) and subtitle u1 (0.8–3.6 s) are active,
    // so this exercises the zoom + burned-in subtitle passes of the composer.
    let frame_png = tmp.path().join("frame-2500.png");
    let (code, json) = run_lumen(&[
        "frame",
        &proj,
        "--output-ms",
        "2500",
        "--out",
        frame_png.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{json}");
    assert_eq!(json["data"]["width"], 1920);
    assert_eq!(json["data"]["height"], 1080);

    let bytes = std::fs::read(&frame_png).expect("png written");
    assert_eq!(&bytes[0..8], b"\x89PNG\r\n\x1a\n", "PNG signature");
    assert_eq!(&bytes[12..16], b"IHDR", "first chunk is the header");
    let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    assert_eq!((w, h), (1920, 1080), "frame is canvas-sized");
    assert!(
        bytes.len() > 10_000,
        "a composed 1080p frame compresses to more than a stub"
    );
}

#[test]
fn frame_rejects_out_of_range_and_missing_output() {
    let tmp = tempfile::tempdir().unwrap();
    let proj = sample_copy(tmp.path());

    // Timeline is 30 s; 40 s is outside the main track.
    let frame_png = tmp.path().join("late.png");
    let (code, json) = run_lumen(&[
        "frame",
        &proj,
        "--output-ms",
        "40000",
        "--out",
        frame_png.to_str().unwrap(),
    ]);
    assert_eq!(code, 1);
    assert_eq!(error_code(&json), "FRAME_OUT_OF_RANGE");

    // Missing --out.
    let (code, json) = run_lumen(&["frame", &proj, "--output-ms", "2500"]);
    assert_eq!(code, 1);
    assert_eq!(error_code(&json), "USAGE");

    // Missing --output-ms.
    let (code, json) = run_lumen(&["frame", &proj, "--out", "x.png"]);
    assert_eq!(code, 1);
    assert_eq!(error_code(&json), "USAGE");
}

fn trim_project_to_2s(root: &Path) {
    use lumen_ir::{
        ApplyPolicy, Command, DirProjectStore, EditorSession, ProjectPackage, ProjectStore, TimeUs,
        Transaction,
    };

    let store = DirProjectStore::open(root);
    let pkg = ProjectPackage::open_and_verify(&store).expect("open sample");
    let mut session = EditorSession::new(pkg.project.ir);
    session
        .commit(Transaction {
            policy: ApplyPolicy::Proposal,
            expected_project: None,
            expected_context: None,
            summary: "trim sample to 2s".into(),
            commands: vec![Command::RippleDeleteRange {
                timeline_range: [TimeUs(2_000_000), TimeUs(30_000_000)],
            }],
        })
        .expect("stage trim");
    session.accept_proposal().expect("accept trim");
    let mut store = DirProjectStore::open(root);
    store.save(session.ir()).expect("persist trim");
}

#[test]
fn export_writes_a_decodable_mp4_of_the_full_project() {
    let tmp = tempfile::tempdir().unwrap();
    let proj = sample_copy(tmp.path());
    trim_project_to_2s(Path::new(&proj));

    let mp4 = tmp.path().join("out.mp4");
    let (code, json) = run_lumen(&["export", &proj, "--out", mp4.to_str().unwrap()]);
    assert_eq!(code, 0, "{json}");
    assert_eq!(json["data"]["duration_us"], 2_000_000);
    let frames = json["data"]["frames"].as_u64().expect("frames reported");
    assert!(frames >= 60, "a 2 s 60 fps project exports >= 60 frames");
    assert!(
        json["data"]["encoder_backend"]
            .as_str()
            .is_some_and(|s| !s.is_empty()),
        "the encoder backend is reported"
    );

    let bytes = std::fs::read(&mp4).expect("mp4 written");
    assert!(bytes.len() > 20_000, "a 2 s 1080p export is not a stub");
    assert_eq!(&bytes[4..8], b"ftyp", "MP4 file type box");
}

#[test]
fn capabilities_advertise_frame_and_export_once_implemented() {
    let (code, json) = run_lumen(&["status"]);
    assert_eq!(code, 0);
    assert_eq!(json["data"]["capabilities"]["frame"], true);
    assert_eq!(json["data"]["capabilities"]["export"], true);
}
