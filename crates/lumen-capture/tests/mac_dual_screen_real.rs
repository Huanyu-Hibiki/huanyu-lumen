//! Real dual-screen mixed-DPI verification tests on macOS (e.g. 2× built-in
//! Retina + 1× external QHD display with negative Core Graphics origin).
//!
//! Skips cleanly on CI, without Screen Recording permission, or when fewer
//! than two active displays are attached.

#![cfg(target_os = "macos")]

use std::time::Duration;

use lumen_capture::mac_display_map::{
    LogicalRect, MainScale, anchor_scale, logical_rect_to_global_px, physical_point_to_logical,
    physical_rect, whole,
};
use lumen_capture::{
    CaptureTarget, RecordingSession, SemanticOutcome, SemanticProbe, SessionConfig,
    active_displays, list_capture_sources, screen_capture_preflight, screen_map_for_target,
};
use lumen_ir::{DirProjectStore, ProjectPackage};
use lumen_media::{FrameDecoder, open_decoder};

static DUAL_SCK_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn require_dual_screen() -> Option<(
    lumen_capture::CaptureDisplayInfo,
    lumen_capture::CaptureDisplayInfo,
    lumen_capture::CaptureSourceCatalog,
)> {
    if std::env::var("CI").is_ok() || !screen_capture_preflight() {
        eprintln!("[skip] mac_dual_screen_real: CI or Screen Recording permission missing");
        return None;
    }
    let catalog = list_capture_sources(std::process::id());
    if catalog.displays.len() < 2 {
        eprintln!(
            "[skip] mac_dual_screen_real: only {} display(s) active",
            catalog.displays.len()
        );
        return None;
    }
    let primary = catalog
        .displays
        .iter()
        .find(|d| d.is_primary)
        .cloned()
        .unwrap_or_else(|| catalog.displays[0].clone());
    let secondary = catalog
        .displays
        .iter()
        .find(|d| d.display_id != primary.display_id)
        .cloned()?;
    Some((primary, secondary, catalog))
}

#[test]
fn real_dual_screen_enumeration_and_coordinate_round_trip() {
    let Some((primary, secondary, catalog)) = require_dual_screen() else {
        return;
    };
    eprintln!("[dual-screen] detected displays:");
    for d in &catalog.displays {
        eprintln!(
            "  id={} primary={} label={} origin=({},{}) logical={}x{} scale={:.2}",
            d.display_id, d.is_primary, d.label, d.x, d.y, d.width, d.height, d.scale_factor
        );
    }
    assert_ne!(primary.display_id, secondary.display_id);

    let all = active_displays();
    let anchor = anchor_scale(
        &all,
        MainScale {
            sx: primary.scale_factor,
            sy: primary.scale_factor,
        },
    );
    let prim_map = screen_map_for_target(&CaptureTarget::PrimaryDisplay).expect("primary map");
    let sec_map = screen_map_for_target(&CaptureTarget::Display {
        display_id: secondary.display_id,
    })
    .expect("secondary map");
    eprintln!("[dual-screen] primary ScreenMap = {prim_map:?}");
    eprintln!("[dual-screen] secondary ScreenMap = {sec_map:?}");

    let exp_prim_w = (f64::from(primary.width) * primary.scale_factor).round() as i32;
    let exp_prim_h = (f64::from(primary.height) * primary.scale_factor).round() as i32;
    let exp_sec_w = (f64::from(secondary.width) * secondary.scale_factor).round() as i32;
    let exp_sec_h = (f64::from(secondary.height) * secondary.scale_factor).round() as i32;
    assert_eq!((prim_map.width, prim_map.height), (exp_prim_w, exp_prim_h));
    assert_eq!((sec_map.width, sec_map.height), (exp_sec_w, exp_sec_h));

    // Verify center points round-trip cleanly to (u ≈ 0.5, v ≈ 0.5) on both displays.
    for (name, d, map) in [
        ("primary", &primary, prim_map),
        ("secondary", &secondary, sec_map),
    ] {
        let cx_px = map.x + map.width / 2;
        let cy_px = map.y + map.height / 2;
        let (u, v) = map.normalize(cx_px, cy_px);
        assert!(
            (u - 0.5).abs() < 0.01 && (v - 0.5).abs() < 0.01,
            "{name} center did not normalize to 0.5: ({u}, {v})"
        );
        let (lx, ly) = physical_point_to_logical(cx_px, cy_px, &all, anchor);
        let exp_lx = f64::from(d.x) + f64::from(d.width) * 0.5;
        let exp_ly = f64::from(d.y) + f64::from(d.height) * 0.5;
        assert!(
            (lx - exp_lx).abs() < 2.0 && (ly - exp_ly).abs() < 2.0,
            "{name} inverse mismatch: got ({lx}, {ly}), expected ({exp_lx}, {exp_ly})"
        );
        let disp_logical = all
            .iter()
            .copied()
            .find(|ld| (ld.x - f64::from(d.x)).abs() < 1.0 && (ld.y - f64::from(d.y)).abs() < 1.0)
            .expect("logical display present");
        let fwd = physical_rect(whole(disp_logical), disp_logical, anchor);
        assert_eq!(fwd, map);
    }
}

#[test]
fn real_dual_screen_captures_secondary_display_at_its_own_resolution() {
    let Some((primary, secondary, _)) = require_dual_screen() else {
        return;
    };
    let _guard = DUAL_SCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let proj_dir = dir.path().join("secondary_full.lumenproj");

    let mut cfg =
        SessionConfig::new(&proj_dir, "dual-sec-full").with_target(CaptureTarget::Display {
            display_id: secondary.display_id,
        });
    cfg.fps = 30;
    cfg.segment_duration_us = 1_000_000;
    cfg.enable_input_telemetry = true;

    let session = RecordingSession::start(cfg).expect("start secondary display capture");
    std::thread::sleep(Duration::from_millis(2200));
    let finalized = session.stop_and_finalize().expect("finalize secondary");
    ProjectPackage::open_and_verify(&DirProjectStore::open(&proj_dir))
        .expect("secondary package verifies");

    let mut dec = open_decoder(&proj_dir.join("media/screen-000.mp4")).expect("open secondary mp4");
    let frame = dec.read_sequential().expect("read frame").expect("frame 0");
    let exp_w = ((f64::from(secondary.width) * secondary.scale_factor).round() as u32) & !1;
    let exp_h = ((f64::from(secondary.height) * secondary.scale_factor).round() as u32) & !1;
    let prim_w = ((f64::from(primary.width) * primary.scale_factor).round() as u32) & !1;
    eprintln!(
        "[dual-screen] secondary full capture: {}x{} (expected {}x{}, primary={}x{}), merged={}, within_gate={}",
        frame.width,
        frame.height,
        exp_w,
        exp_h,
        prim_w,
        ((f64::from(primary.height) * primary.scale_factor).round() as u32) & !1,
        finalized.remux.segments_merged,
        finalized.sync_report.within_gate
    );
    assert_eq!(
        (frame.width, frame.height),
        (exp_w, exp_h),
        "secondary display must be captured at its own physical resolution"
    );
    assert!(frame.y.iter().any(|&p| p != 0), "captured frame non-blank");
    assert!(
        finalized.sync_report.within_gate,
        "sync report failed 16ms gate: {:?}",
        finalized.sync_report
    );
}

#[test]
fn real_dual_screen_captures_region_on_secondary_display_at_secondary_scale() {
    let Some((_primary, secondary, _)) = require_dual_screen() else {
        return;
    };
    let _guard = DUAL_SCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let proj_dir = dir.path().join("secondary_region.lumenproj");

    let reg_w = 800_u32;
    let reg_h = 600_u32;
    let mut cfg =
        SessionConfig::new(&proj_dir, "dual-sec-region").with_target(CaptureTarget::Region {
            display_id: secondary.display_id,
            x: 200,
            y: 150,
            width: reg_w,
            height: reg_h,
        });
    cfg.fps = 30;
    cfg.segment_duration_us = 1_000_000;
    cfg.enable_input_telemetry = true;

    let session = RecordingSession::start(cfg).expect("start secondary region capture");
    std::thread::sleep(Duration::from_millis(1800));
    let finalized = session
        .stop_and_finalize()
        .expect("finalize secondary region");
    ProjectPackage::open_and_verify(&DirProjectStore::open(&proj_dir))
        .expect("secondary region package verifies");

    let mut dec =
        open_decoder(&proj_dir.join("media/screen-000.mp4")).expect("open secondary region mp4");
    let frame = dec.read_sequential().expect("read frame").expect("frame 0");
    let exp_w = ((f64::from(reg_w) * secondary.scale_factor).round() as u32) & !1;
    let exp_h = ((f64::from(reg_h) * secondary.scale_factor).round() as u32) & !1;
    eprintln!(
        "[dual-screen] secondary region capture: {}x{} (expected {}x{}), merged={}",
        frame.width, frame.height, exp_w, exp_h, finalized.remux.segments_merged
    );
    assert_eq!(
        (frame.width, frame.height),
        (exp_w, exp_h),
        "secondary region must use secondary display scale, not primary Retina scale"
    );
    assert!(frame.y.iter().any(|&p| p != 0), "region frame non-blank");
}

#[test]
fn real_dual_screen_window_and_ax_probe_normalize_inside_unit_square() {
    let Some((primary, secondary, catalog)) = require_dual_screen() else {
        return;
    };
    let sec_map = screen_map_for_target(&CaptureTarget::Display {
        display_id: secondary.display_id,
    })
    .expect("secondary map");
    let all = active_displays();
    let anchor = anchor_scale(
        &all,
        MainScale {
            sx: primary.scale_factor,
            sy: primary.scale_factor,
        },
    );

    // Pick a window centred on the secondary display if one exists, else the display centre.
    let probe_pt = catalog
        .windows
        .iter()
        .find(|w| {
            let cx = w.x + (w.width as i32) / 2;
            let cy = w.y + (w.height as i32) / 2;
            cx >= secondary.x
                && cx < secondary.x + secondary.width as i32
                && cy >= secondary.y
                && cy < secondary.y + secondary.height as i32
        })
        .map(|w| {
            let r = logical_rect_to_global_px(
                LogicalRect {
                    x: f64::from(w.x),
                    y: f64::from(w.y),
                    w: f64::from(w.width),
                    h: f64::from(w.height),
                },
                &all,
                anchor,
            );
            ((r.left + r.right) / 2, (r.top + r.bottom) / 2)
        })
        .unwrap_or((
            sec_map.x + sec_map.width / 2,
            sec_map.y + sec_map.height / 2,
        ));

    let probe = SemanticProbe::new(sec_map).expect("SemanticProbe on secondary display");
    let outcome = probe.probe_click(probe_pt.0, probe_pt.1);
    eprintln!(
        "[dual-screen] probe at {probe_pt:?} -> {:?}",
        match &outcome {
            SemanticOutcome::Hit(h) => format!(
                "Hit tier={} win={} elem={:?} win_rect={:?}",
                h.tier, h.window_name, h.element_rect, h.window_rect
            ),
            SemanticOutcome::NoElement => "NoElement".into(),
            SemanticOutcome::Throttled => "Throttled".into(),
        }
    );
    if let SemanticOutcome::Hit(hit) = outcome {
        for (label, r) in [("window", hit.window_rect), ("element", hit.element_rect)] {
            assert!(
                r.x >= 0.0 && r.y >= 0.0 && r.w > 0.0 && r.h > 0.0 && r.x <= 1.0 && r.y <= 1.0,
                "{label} rect out of [0,1]: {r:?}"
            );
        }
    }
}
