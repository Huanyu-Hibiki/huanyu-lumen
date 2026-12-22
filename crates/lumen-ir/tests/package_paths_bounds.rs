//! `open_and_verify` path safety and timestamp bounds (plan M0-3: backslash path and
//! out-of-bounds timestamps are rejected). Fixtures from `common::package`.

mod common;

use common::package::*;
use lumen_ir::{PackageError, ProjectPackage, SegmentAnchor, TimeUs};

// ---- cross-platform path separators --------------------------------------------------

#[test]
fn backslash_path_is_rejected_in_both_the_ir_and_the_manifest() {
    let mut store = valid_store();
    edit_screen_rel_path(&mut store, "media\\screen-000.mp4");
    assert!(matches!(
        ProjectPackage::open_and_verify(&store),
        Err(PackageError::UnsafePath { path, .. }) if path == "media\\screen-000.mp4"
    ));

    let mut store = valid_store();
    rewrite_manifest(&mut store, |m| {
        let v = m.files.remove("media/mic.wav").unwrap();
        m.files.insert("media\\mic.wav".into(), v);
    });
    assert!(matches!(
        ProjectPackage::open_and_verify(&store),
        Err(PackageError::UnsafePath { path, .. }) if path == "media\\mic.wav"
    ));
}

#[test]
fn parent_relative_absolute_and_degenerate_paths_are_rejected() {
    for bad in [
        "../escape.mp4",
        "media/../project.json",
        "/abs/media/x.mp4",
        "C:/media/x.mp4",
        "media//x.mp4",
        "./media.mp4",
        "",
    ] {
        let mut store = valid_store();
        edit_screen_rel_path(&mut store, bad);
        assert!(
            matches!(ProjectPackage::open_and_verify(&store), Err(PackageError::UnsafePath { path, .. }) if path == bad),
            "{bad:?} must be unsafe"
        );
    }
}

// ---- out-of-bounds timestamps --------------------------------------------------------

#[test]
fn media_segments_must_stay_inside_their_material() {
    // Source end beyond the 30s screen material.
    let store = with_ir(|ir| {
        let main = ir.tracks.iter_mut().find(|t| t.id == "t_main").unwrap();
        main.segments[0].anchor = SegmentAnchor::Media {
            material_id: "m_screen".into(),
            source: [TimeUs(0), TimeUs(30_000_001)],
            speed: 1.0,
        };
    });
    assert!(matches!(
        ProjectPackage::open_and_verify(&store),
        Err(PackageError::TimestampOutOfBounds { segment_id, .. }) if segment_id == "s1"
    ));

    // Negative start.
    let store = with_ir(|ir| {
        let main = ir.tracks.iter_mut().find(|t| t.id == "t_main").unwrap();
        main.segments[0].anchor = SegmentAnchor::Media {
            material_id: "m_screen".into(),
            source: [TimeUs(-1), TimeUs(1_000_000)],
            speed: 1.0,
        };
    });
    assert!(matches!(
        ProjectPackage::open_and_verify(&store),
        Err(PackageError::TimestampOutOfBounds { .. })
    ));

    // End before start.
    let store = with_ir(|ir| {
        let main = ir.tracks.iter_mut().find(|t| t.id == "t_main").unwrap();
        main.segments[0].anchor = SegmentAnchor::Media {
            material_id: "m_screen".into(),
            source: [TimeUs(5_000_000), TimeUs(4_000_000)],
            speed: 1.0,
        };
    });
    assert!(matches!(
        ProjectPackage::open_and_verify(&store),
        Err(PackageError::TimestampOutOfBounds { .. })
    ));

    // Zero speed would make the timeline length infinite.
    let store = with_ir(|ir| {
        let main = ir.tracks.iter_mut().find(|t| t.id == "t_main").unwrap();
        main.segments[0].anchor = SegmentAnchor::Media {
            material_id: "m_screen".into(),
            source: [TimeUs(0), TimeUs(1_000_000)],
            speed: 0.0,
        };
    });
    assert!(matches!(
        ProjectPackage::open_and_verify(&store),
        Err(PackageError::TimestampOutOfBounds { .. })
    ));
}

#[test]
fn derived_anchors_and_material_origins_are_bounded_too() {
    // Zoom cue anchored beyond the material.
    let store = with_ir(|ir| {
        let zoom = ir.tracks.iter_mut().find(|t| t.id == "t_zoom").unwrap();
        match &mut zoom.segments[0].anchor {
            SegmentAnchor::Derived { anchor } => {
                anchor.source = [TimeUs(29_000_000), TimeUs(31_000_000)]
            }
            _ => unreachable!(),
        }
    });
    assert!(matches!(
        ProjectPackage::open_and_verify(&store),
        Err(PackageError::TimestampOutOfBounds { segment_id, .. }) if segment_id == "z1"
    ));

    // Negative origin_us on a material.
    let store = with_ir(|ir| ir.materials.get_mut("m_camera").unwrap().origin_us = TimeUs(-1));
    assert!(matches!(
        ProjectPackage::open_and_verify(&store),
        Err(PackageError::TimestampOutOfBounds { segment_id, .. }) if segment_id == "m_camera"
    ));

    // Segment referencing a material that does not exist.
    let store = with_ir(|ir| {
        let main = ir.tracks.iter_mut().find(|t| t.id == "t_main").unwrap();
        main.segments[0].anchor = SegmentAnchor::Media {
            material_id: "m_ghost".into(),
            source: [TimeUs(0), TimeUs(1_000_000)],
            speed: 1.0,
        };
    });
    assert!(matches!(
        ProjectPackage::open_and_verify(&store),
        Err(PackageError::UnknownMaterial { material_id, segment_id }) if material_id == "m_ghost" && segment_id == "s1"
    ));
}

#[test]
fn bounds_are_inclusive_at_the_material_duration() {
    // A segment that ends exactly at the material duration is fine.
    let store = with_ir(|ir| {
        let main = ir.tracks.iter_mut().find(|t| t.id == "t_main").unwrap();
        main.segments[0].anchor = SegmentAnchor::Media {
            material_id: "m_screen".into(),
            source: [TimeUs(0), TimeUs(30_000_000)],
            speed: 1.0,
        };
    });
    assert!(ProjectPackage::open_and_verify(&store).is_ok());
}

#[test]
fn markers_and_subtitle_words_are_validated_for_material_and_bounds() {
    use lumen_ir::{AnchorKind, Marker, Payload, SourceAnchor};
    let bad_marker_mat = with_ir(|ir| {
        ir.markers.push(Marker {
            id: "mk_bad".into(),
            anchor: SourceAnchor {
                kind: AnchorKind::Source,
                material_id: "ghost".into(),
                source: [TimeUs(0), TimeUs(1_000)],
            },
            label: "bad".into(),
        });
    });
    assert!(matches!(
        ProjectPackage::open_and_verify(&bad_marker_mat),
        Err(PackageError::UnknownMaterial { material_id, segment_id }) if material_id == "ghost" && segment_id == "mk_bad"
    ));

    let bad_marker_bounds = with_ir(|ir| {
        ir.markers.push(Marker {
            id: "mk_oob".into(),
            anchor: SourceAnchor {
                kind: AnchorKind::Source,
                material_id: "m_screen".into(),
                source: [TimeUs(0), TimeUs(99_000_000)],
            },
            label: "oob".into(),
        });
    });
    assert!(matches!(
        ProjectPackage::open_and_verify(&bad_marker_bounds),
        Err(PackageError::TimestampOutOfBounds { segment_id, .. }) if segment_id == "mk_oob"
    ));

    let bad_word_bounds = with_ir(|ir| {
        let sub = ir.tracks.iter_mut().find(|t| t.id == "t_sub").unwrap();
        if let Payload::Subtitle { words, .. } = &mut sub.segments[0].payload {
            words[0].source = [TimeUs(0), TimeUs(99_000_000)];
        }
    });
    assert!(matches!(
        ProjectPackage::open_and_verify(&bad_word_bounds),
        Err(PackageError::TimestampOutOfBounds { .. })
    ));
}
