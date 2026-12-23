//! Regression tests for deterministic 400 ms `pip_auto_avoid` hysteresis.

use lumen_ir::{
    AnchorKind, Payload, PipCorner, ProjectIr, Segment, SegmentAnchor, SourceAnchor, TimeUs,
    TrackKind, ZoomOrigin, eval_camera,
};

fn golden() -> ProjectIr {
    serde_json::from_str(include_str!("fixtures/project-v2.json"))
        .expect("architecture §5.2 literal project.json must deserialize")
}

#[test]
fn pip_auto_avoid_applies_400ms_hysteresis() {
    let mut ir = golden();
    // Place a short (200 ms) bottom-right zoom cue and a long (600 ms) one.
    ir.track_mut(TrackKind::Zoom).unwrap().segments = vec![
        Segment {
            id: "z_short".into(),
            anchor: SegmentAnchor::Derived {
                anchor: SourceAnchor {
                    kind: AnchorKind::Source,
                    material_id: "m_screen".into(),
                    source: [TimeUs(1_000_000), TimeUs(1_200_000)],
                },
            },
            payload: Payload::Zoom {
                rect: [0.6, 0.6, 0.35, 0.35],
                scale: 2.0,
                easing_in_us: TimeUs(0),
                easing_out_us: TimeUs(0),
                origin: ZoomOrigin::UserManual,
            },
        },
        Segment {
            id: "z_long".into(),
            anchor: SegmentAnchor::Derived {
                anchor: SourceAnchor {
                    kind: AnchorKind::Source,
                    material_id: "m_screen".into(),
                    source: [TimeUs(2_000_000), TimeUs(2_600_000)],
                },
            },
            payload: Payload::Zoom {
                rect: [0.6, 0.6, 0.35, 0.35],
                scale: 2.0,
                easing_in_us: TimeUs(0),
                easing_out_us: TimeUs(0),
                origin: ZoomOrigin::UserManual,
            },
        },
    ];
    // During the 200 ms cue the PiP must NOT move.
    assert_eq!(
        eval_camera(&ir, TimeUs(1_199_000)).unwrap().preferred,
        PipCorner::BottomRight
    );
    // 100 ms into the 600 ms cue it still hasn't hit the 400 ms dwell.
    assert_eq!(
        eval_camera(&ir, TimeUs(2_100_000)).unwrap().preferred,
        PipCorner::BottomRight
    );
    // After 400 ms continuous obstruction it relocates away from BottomRight.
    assert_ne!(
        eval_camera(&ir, TimeUs(2_500_000)).unwrap().preferred,
        PipCorner::BottomRight
    );
}
