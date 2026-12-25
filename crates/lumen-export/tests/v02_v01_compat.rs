//! v0.1 backward-compatibility regression test (v0.2 exit gate D8 / D10).
//!
//! Creates a self-contained `.lumenproj` whose raw `project.json` matches the v0.1
//! schema (no `framing_mode` field), verifies `ProjectPackage::open_and_verify`,
//! switches to `9:16` via `EditorSession::commit(Command::SetCanvasLayout)`,
//! exports cleanly at `1080x1920`, then undoes and verifies the exact original
//! fingerprint and omission of `framing_mode`.

#![cfg(any(windows, target_os = "macos"))]

use std::path::{Path, PathBuf};

use lumen_export::export_project::export_project;
use lumen_ir::{
    ApplyPolicy, Command, DirProjectStore, EditorSession, FramingMode, ProjectPackage,
    ProjectStore, SCHEMA_VERSION, Transaction, sha256,
};
use lumen_media::{EncoderConfig, open_decoder, open_video_encoder_for};

const V01_RAW_PROJECT_JSON: &str = r##"{
  "schema_version": 2,
  "project_id": "proj_v01_compat",
  "canvas": {
    "width": 1920,
    "height": 1080,
    "fps": 60,
    "aspect": "16:9",
    "background": { "kind": "gradient", "angle_deg": 135, "stops": ["#131b2e", "#090d17"] },
    "padding_ratio": 0.06,
    "corner_radius_px": 16.0,
    "shadow_intensity": 0.35
  },
  "materials": {
    "m_screen": {
      "kind": "screen_video",
      "rel_path": "media/screen-000.mp4",
      "width": 320,
      "height": 180,
      "duration_us": 100000,
      "origin_us": 0,
      "has_cursor_baked": false
    }
  },
  "telemetry": {
    "input": "telemetry/input.jsonl",
    "semantic": "telemetry/semantic.jsonl"
  },
  "transcript": {
    "rel_path": "transcript/raw.json",
    "model": "none",
    "engine": "none"
  },
  "tracks": [
    {
      "id": "t_main",
      "kind": "main_video",
      "segments": [
        {
          "id": "s1",
          "material_id": "m_screen",
          "source": [0, 100000],
          "speed": 1.0,
          "payload": { "type": "plain" }
        }
      ]
    }
  ],
  "cursor": { "visible": false, "smoothing": 0.0, "size_scale": 1.0, "click_ripple": false },
  "markers": []
}"##;

fn temp_pkg_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lumen-v01-compat-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("media")).expect("create media");
    std::fs::create_dir_all(dir.join("telemetry")).expect("create telemetry");
    std::fs::create_dir_all(dir.join("transcript")).expect("create transcript");
    dir
}

fn write_synth_mp4(path: &Path, width: u32, height: u32, frames: u32) {
    let cfg = EncoderConfig {
        width,
        height,
        fps: 60,
        bitrate_bps: 2_000_000,
    };
    let mut enc = open_video_encoder_for(path, cfg, None, false).expect("open synth encoder");
    let y_len = (width * height) as usize;
    let mut nv12 = vec![128_u8; y_len + y_len / 2];
    nv12[..y_len].fill(140);
    for i in 0..frames {
        enc.write_frame((i64::from(i) * 1_000_000) / 60, &nv12)
            .expect("write frame");
    }
    enc.finalize().expect("finalize mp4");
}

#[test]
fn v01_package_opens_switches_to_9_16_exports_and_undoes_losslessly() {
    assert!(
        !V01_RAW_PROJECT_JSON.contains("framing_mode"),
        "raw v0.1 JSON fixture must omit framing_mode"
    );

    let dir = temp_pkg_dir();
    let mp4_rel = "media/screen-000.mp4";
    write_synth_mp4(&dir.join(mp4_rel), 320, 180, 6);
    std::fs::write(dir.join("telemetry/input.jsonl"), "").expect("write input.jsonl");
    std::fs::write(dir.join("telemetry/semantic.jsonl"), "").expect("write semantic.jsonl");
    std::fs::write(dir.join("transcript/raw.json"), "{}").expect("write raw.json");
    std::fs::write(dir.join("project.json"), V01_RAW_PROJECT_JSON).expect("write project.json");

    let mut file_entries = Vec::new();
    for rel in [
        mp4_rel,
        "telemetry/input.jsonl",
        "telemetry/semantic.jsonl",
        "transcript/raw.json",
    ] {
        let bytes = std::fs::read(dir.join(rel)).expect("read input for manifest");
        file_entries.push(format!("    \"{rel}\": \"{}\"", sha256(&bytes).as_str()));
    }
    let manifest_json = format!(
        "{{\n  \"schema_version\": {SCHEMA_VERSION},\n  \"generator\": {{ \"name\": \"huanyu-lumen-v01-compat-test\", \"version\": \"0.1.0\" }},\n  \"encoder_profile\": {{}},\n  \"files\": {{\n{}\n  }}\n}}",
        file_entries.join(",\n")
    );
    std::fs::write(dir.join("manifest.json"), manifest_json).expect("write manifest.json");

    let mut store = DirProjectStore::open(&dir);
    let pkg = ProjectPackage::open_and_verify(&store).expect("open and verify v0.1 package");
    assert_eq!(pkg.project.ir.canvas.framing_mode, None);
    assert_eq!(pkg.project.ir.canvas.aspect, "16:9");

    let mut session = EditorSession::new(pkg.project.ir);
    let orig_fp = session.project_fingerprint();

    session
        .commit(Transaction {
            policy: ApplyPolicy::Proposal,
            expected_project: None,
            expected_context: None,
            summary: "set_canvas_layout".into(),
            commands: vec![Command::SetCanvasLayout {
                aspect: "9:16".into(),
                framing_mode: None,
            }],
        })
        .expect("stage SetCanvasLayout");
    session.accept_proposal().expect("accept SetCanvasLayout");

    assert_eq!(session.ir().canvas.aspect, "9:16");
    assert_eq!(
        (session.ir().canvas.width, session.ir().canvas.height),
        (1080, 1920)
    );
    assert_eq!(
        session.ir().canvas.framing_mode,
        Some(FramingMode::SmartCrop)
    );

    let out_mp4 = dir.join("export-9x16.mp4");
    let export = export_project(&dir, session.ir(), &out_mp4, 6_000_000)
        .expect("export v0.1 package at 1080x1920");
    assert!(export.frames >= 1, "exported MP4 must contain frames");

    let mut dec = open_decoder(&out_mp4).expect("open exported mp4");
    let frame = dec
        .read_sequential()
        .expect("decode frame 0")
        .expect("non-empty exported mp4");
    assert_eq!((frame.width, frame.height), (1080, 1920));
    drop(dec);

    session.undo().expect("undo SetCanvasLayout");
    assert_eq!(session.project_fingerprint(), orig_fp);
    assert_eq!(session.ir().canvas.framing_mode, None);
    store
        .save(session.ir())
        .expect("save restored v0.1 project.json");
    let reserialized =
        std::fs::read_to_string(dir.join("project.json")).expect("read project.json");
    assert!(
        !reserialized.contains("framing_mode"),
        "reserialized v0.1 JSON after undo must omit framing_mode"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
