//! Property tests (plan M0-2 seam: "proptest 任意剪辑序列后投影往返一致性").
//!
//! Rounding makes exactness depend on the speed, so three classes are asserted:
//! - speed 1.0: both directions round-trip exactly;
//! - dyadic speeds {0.5, 2, 4}: timeline -> source -> timeline stays within 2us
//!   (`0.5 / speed + 0.5 <= 1.5`), because sub-microseconds do not exist on the other side;
//! - any speed in (0, 4]: source -> timeline -> source stays within 3us
//!   (`0.5 * speed + 0.5 <= 2.5`).

use std::collections::BTreeMap;

use lumen_ir::{
    AnchorKind, ApplyPolicy, Command, EditorSession, Material, MaterialKind, MemProjectStore,
    Payload, ProjectIr, ProjectStore, Segment, SegmentAnchor, SourceAnchor, TimeUs, Track,
    TrackKind, Transaction, WordSpan, ZoomOrigin, project_source_to_timeline,
    project_timeline_to_source, timeline_duration,
};
use proptest::prelude::*;

fn golden() -> ProjectIr {
    let json = include_str!("fixtures/project-v2.json");
    serde_json::from_str(json).expect("golden")
}

fn dyadic_speed() -> impl Strategy<Value = f64> {
    prop_oneof![Just(0.5), Just(1.0), Just(2.0), Just(4.0)]
}

/// Speeds with two decimals in (0, 4]; deliberately includes non-dyadic values.
fn any_speed() -> impl Strategy<Value = f64> {
    (1u16..=400).prop_map(|cents| f64::from(cents) / 100.0)
}

/// A `main_video` track whose segments tile the source range `[0, total)` with no gaps.
fn main_track(speed: impl Strategy<Value = f64>) -> impl Strategy<Value = Vec<Segment>> {
    prop::collection::vec((speed, 1_000i64..=10_000_000i64), 1..=6).prop_map(|pairs| {
        let mut cursor = 0_i64;
        pairs
            .into_iter()
            .enumerate()
            .map(|(i, (speed, len))| {
                let seg = Segment {
                    id: format!("s{}", i + 1),
                    anchor: SegmentAnchor::Media {
                        material_id: "m_screen".into(),
                        source: [TimeUs(cursor), TimeUs(cursor + len)],
                        speed,
                    },
                    payload: Payload::Plain,
                };
                cursor += len;
                seg
            })
            .collect()
    })
}

fn with_main_track(segments: Vec<Segment>) -> ProjectIr {
    let mut ir = golden();
    let total_source = match &segments.last().map(|s| &s.anchor) {
        Some(SegmentAnchor::Media { source, .. }) => source[1].0,
        _ => unreachable!("generated main tracks are media-only"),
    };
    ir.materials.get_mut("m_screen").unwrap().duration_us = TimeUs(total_source);
    ir.tracks
        .iter_mut()
        .find(|t| t.kind == TrackKind::MainVideo)
        .unwrap()
        .segments = segments;
    ir
}

fn proposal(commands: Vec<Command>) -> Transaction {
    Transaction {
        policy: ApplyPolicy::Proposal,
        expected_project: None,
        expected_context: None,
        summary: "property".into(),
        commands,
    }
}

/// Applies a proposal and returns the resulting IR.
fn applied(ir: &ProjectIr, commands: Vec<Command>) -> Result<ProjectIr, lumen_ir::IrError> {
    let mut s = EditorSession::new(ir.clone());
    s.commit(proposal(commands))?;
    s.accept_proposal()?;
    Ok(s.ir().clone())
}

fn main_count(ir: &ProjectIr) -> usize {
    ir.tracks
        .iter()
        .find(|t| t.kind == TrackKind::MainVideo)
        .unwrap()
        .segments
        .len()
}

proptest! {
    #[test]
    fn unit_speed_round_trips_exactly_both_ways(segments in main_track(Just(1.0)), seed in any::<u64>()) {
        let ir = with_main_track(segments);
        let total = timeline_duration(&ir).0;
        let t = i64::try_from(seed % (total as u64 + 1)).unwrap();

        let s = project_timeline_to_source(&ir, "m_screen", TimeUs(t)).expect("inside the extent always maps");
        prop_assert_eq!(project_source_to_timeline(&ir, "m_screen", s), Some(TimeUs(t)));
        prop_assert_eq!(project_timeline_to_source(&ir, "m_screen", s), Some(s));
    }

    #[test]
    fn dyadic_speeds_keep_the_timeline_within_two_microseconds(segments in main_track(dyadic_speed()), seed in any::<u64>()) {
        let ir = with_main_track(segments);
        let total = timeline_duration(&ir).0;
        let t = i64::try_from(seed % (total as u64 + 1)).unwrap();

        // Sub-microsecond source instants do not exist, so a 0.5x odd timeline microsecond
        // lands on a neighbour: |t' - t| <= 0.5 / speed + 0.5 <= 1.5 for speed >= 0.5.
        let s = project_timeline_to_source(&ir, "m_screen", TimeUs(t)).expect("inside the extent always maps");
        let back = project_source_to_timeline(&ir, "m_screen", s).expect("s is on the timeline");
        prop_assert!((back.0 - t).abs() <= 2, "timeline drift {}us at t={t}us", back.0 - t);

        // Outside the extent there is nothing, on either side.
        prop_assert_eq!(project_timeline_to_source(&ir, "m_screen", TimeUs(total + 1)), None);
        prop_assert_eq!(project_timeline_to_source(&ir, "m_screen", TimeUs(-1)), None);

        // Monotonic: one microsecond later on the timeline never maps earlier in source.
        if t < total {
            let s_next = project_timeline_to_source(&ir, "m_screen", TimeUs(t + 1)).unwrap();
            prop_assert!(s_next >= s);
        }
    }

    #[test]
    fn any_speed_round_trips_source_within_three_microseconds(segments in main_track(any_speed()), seed in any::<u64>()) {
        let ir = with_main_track(segments);
        let total = timeline_duration(&ir).0;
        let t = i64::try_from(seed % (total as u64 + 1)).unwrap();

        let s = project_timeline_to_source(&ir, "m_screen", TimeUs(t)).expect("inside the extent always maps");
        let back = project_source_to_timeline(&ir, "m_screen", s).expect("s is on the timeline");
        let again = project_timeline_to_source(&ir, "m_screen", back).unwrap();
        prop_assert!((again.0 - s.0).abs() <= 3, "source drift {}us at t={t}us", again.0 - s.0);
    }

    #[test]
    fn splitting_never_moves_a_source_position_nor_changes_total_duration(segments in main_track(dyadic_speed()), seed in any::<u64>()) {
        let before = with_main_track(segments);
        let total = timeline_duration(&before).0;
        let count_before = main_count(&before);
        let t = i64::try_from(seed % (total as u64 + 1)).unwrap();

        match applied(&before, vec![Command::SplitMainAt { timeline_us: TimeUs(t) }]) {
            Ok(after) => {
                prop_assert_eq!(timeline_duration(&after).0, total, "a split preserves the total duration");
                prop_assert_eq!(main_count(&after), count_before + 1);
                // Nothing before or after the cut moved on the timeline.
                for s in [0_i64, t, total, total / 3] {
                    let source = project_timeline_to_source(&before, "m_screen", TimeUs(s));
                    prop_assert_eq!(source, project_timeline_to_source(&after, "m_screen", TimeUs(s)));
                    if let Some(source) = source {
                        prop_assert_eq!(
                            project_source_to_timeline(&before, "m_screen", source),
                            project_source_to_timeline(&after, "m_screen", source)
                        );
                    }
                }
            }
            // Only a boundary (start, end, or a segment seam) may refuse a split.
            Err(lumen_ir::IrError::InvalidSplitPoint { .. }) => {}
            Err(other) => prop_assert!(false, "unexpected error {other:?} at t={t}"),
        }
    }

    #[test]
    fn deleting_a_segment_removes_exactly_that_segment_and_nothing_else(segments in main_track(dyadic_speed()), pick in any::<usize>()) {
        let before = with_main_track(segments);
        let total = timeline_duration(&before).0;
        let track = before.tracks.iter().find(|t| t.kind == TrackKind::MainVideo).unwrap();
        let id = track.segments[pick % track.segments.len()].id.clone();

        let after = applied(&before, vec![Command::DeleteSegment { segment_id: id.clone() }]).unwrap();
        prop_assert_eq!(main_count(&after), track.segments.len() - 1);
        prop_assert!(!after.segment(&id).is_some(), "the deleted segment must be gone");
        let removed = total - timeline_duration(&after).0;
        // Deleting the only segment empties the timeline; otherwise something remains.
        if track.segments.len() == 1 {
            prop_assert_eq!(removed, total);
        } else {
            prop_assert!(removed > 0 && removed < total, "removing {removed}us of {total}us");
        }

        // Deleting an unknown id is refused without a trace.
        let mut s = EditorSession::new(after.clone());
        let err = s.commit(proposal(vec![Command::DeleteSegment { segment_id: "does-not-exist".into() }])).unwrap_err();
        prop_assert_eq!(err, lumen_ir::IrError::UnknownSegment { segment_id: "does-not-exist".into() });
        prop_assert_eq!(s.ir(), &after);
    }
}

// ---- Random IR serialization round trip -------------------------------------------

fn material(kind: MaterialKind) -> impl Strategy<Value = Material> {
    (
        "[a-z_]{1,12}",
        1_000i64..=50_000_000,
        0i64..=100_000,
        any::<bool>(),
        any::<bool>(),
    )
        .prop_map(
            move |(name, dur, origin, has_video_fields, has_cursor)| Material {
                kind,
                rel_path: format!("media/{name}.bin"),
                width: has_video_fields.then_some(1920),
                height: has_video_fields.then_some(1080),
                sample_rate: (!has_video_fields).then_some(48_000),
                channels: (!has_video_fields).then_some(2),
                duration_us: TimeUs(dur),
                origin_us: TimeUs(origin),
                has_cursor_baked: has_cursor.then_some(false),
            },
        )
}

fn any_material() -> impl Strategy<Value = Material> {
    prop_oneof![
        material(MaterialKind::ScreenVideo),
        material(MaterialKind::CameraVideo),
        material(MaterialKind::MicAudio),
        material(MaterialKind::SystemAudio),
    ]
}

fn derived_segment(id: String, kind: TrackKind, span: (i64, i64)) -> Segment {
    let (a, b) = (span.0.min(span.1), span.0.max(span.1));
    let anchor = SourceAnchor {
        kind: AnchorKind::Source,
        material_id: "m_screen".into(),
        source: [TimeUs(a), TimeUs(b)],
    };
    let payload = match kind {
        TrackKind::Zoom => Payload::Zoom {
            rect: [0.1, 0.1, 0.5, 0.5],
            scale: 1.5,
            easing_in_us: TimeUs(300_000),
            easing_out_us: TimeUs(300_000),
            origin: ZoomOrigin::UserManual,
        },
        TrackKind::Subtitle => Payload::Subtitle {
            text: "部署 按钮".into(),
            words: vec![WordSpan {
                word: "部署".into(),
                source: [TimeUs(a), TimeUs(b)],
                confidence: 0.9,
                corrected_from: Some("部暑".into()),
            }],
        },
        _ => Payload::Step {
            title: "点击「部署」".into(),
            click_ids: vec!["clk_1".into()],
        },
    };
    Segment {
        id,
        anchor: SegmentAnchor::Derived { anchor },
        payload,
    }
}

/// A project with random materials, random derived segments and random payload flags.
fn any_ir() -> impl Strategy<Value = ProjectIr> {
    let materials = prop::collection::vec(any_material(), 1..=4).prop_map(|list| {
        list.into_iter()
            .enumerate()
            .map(|(i, m)| (format!("m_{i}"), m))
            .collect::<BTreeMap<_, _>>()
    });
    let derived = prop::collection::vec((0usize..3, any::<bool>(), any::<(i64, i64)>()), 0..=6);
    (materials, derived, any::<bool>(), any::<bool>()).prop_map(
        |(materials, derived, camera_mirror, audio_muted)| {
            let mut ir = golden();
            ir.materials = materials;
            ir.tracks.retain(|t| {
                !matches!(
                    t.kind,
                    TrackKind::Zoom | TrackKind::Subtitle | TrackKind::Step
                )
            });
            for (i, (which, _present, span)) in derived.into_iter().enumerate() {
                let kind = [TrackKind::Zoom, TrackKind::Subtitle, TrackKind::Step][which];
                if ir.tracks.iter().all(|t| t.kind != kind) {
                    ir.tracks.push(Track {
                        id: format!("t_{i}"),
                        kind,
                        segments: vec![],
                    });
                }
                let track = ir.tracks.iter_mut().find(|t| t.kind == kind).unwrap();
                track
                    .segments
                    .push(derived_segment(format!("d{i}"), kind, span));
            }
            for seg in ir.tracks.iter_mut().flat_map(|t| t.segments.iter_mut()) {
                match &mut seg.payload {
                    Payload::Camera { mirror, .. } => *mirror = camera_mirror,
                    Payload::Audio { muted, .. } => *muted = audio_muted,
                    _ => {}
                }
            }
            ir
        },
    )
}

proptest! {
    #[test]
    fn store_round_trip_preserves_every_ir_and_its_fingerprint(ir in any_ir()) {
        let mut store = MemProjectStore::new();
        store.insert("telemetry/input.jsonl", b"{}\n");
        store.insert("telemetry/semantic.jsonl", b"");
        store.save(&ir).unwrap();
        let loaded = store.load().unwrap();
        prop_assert_eq!(&loaded.ir, &ir);
        prop_assert_eq!(loaded.ir.project_fingerprint(), ir.project_fingerprint());
    }
}
