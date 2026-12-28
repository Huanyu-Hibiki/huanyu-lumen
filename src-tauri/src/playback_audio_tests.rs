use super::*;
use lumen_ir::{
    AnchorKind, Background, BackgroundKind, Canvas, CursorStyle, FramingMode, Material,
    MaterialKind, Payload, ProjectIr, Segment, SegmentAnchor, SourceAnchor, Telemetry, TimeUs,
    Track, TrackKind, Transcript,
};
use lumen_media::{DecodedFrame, DecoderError, DecoderInfo, FrameDecoder, PlaybackEngine};
use std::collections::BTreeMap;

struct DummyDecoder(DecoderInfo);

impl FrameDecoder for DummyDecoder {
    fn info(&self) -> &DecoderInfo {
        &self.0
    }

    fn seek_and_read(&mut self, t_us: i64) -> Result<DecodedFrame, DecoderError> {
        Ok(DecodedFrame {
            width: 2,
            height: 2,
            y: vec![16; 4],
            y_stride: 2,
            uv: vec![128; 2],
            uv_stride: 2,
            pts_us: t_us,
        })
    }

    fn read_sequential(&mut self) -> Result<Option<DecodedFrame>, DecoderError> {
        Ok(None)
    }
}

fn make_ir(duration_us: i64) -> ProjectIr {
    let mut materials = BTreeMap::new();
    materials.insert(
        "m_screen".into(),
        Material {
            kind: MaterialKind::ScreenVideo,
            rel_path: "media/screen.mp4".into(),
            duration_us: TimeUs(duration_us),
            origin_us: TimeUs(0),
            width: Some(2),
            height: Some(2),
            sample_rate: None,
            channels: None,
            has_cursor_baked: Some(false),
        },
    );
    ProjectIr {
        schema_version: 2,
        project_id: "sync_test".into(),
        canvas: Canvas {
            width: 2,
            height: 2,
            fps: 60,
            aspect: "16:9".into(),
            framing_mode: None,
            background: Background {
                kind: BackgroundKind::Gradient,
                angle_deg: 135,
                stops: vec!["#000000".into(), "#000000".into()],
            },
            padding_ratio: 0.0,
            corner_radius_px: 0.0,
            shadow_intensity: 0.0,
        },
        telemetry: Telemetry {
            input: "telemetry/input.jsonl".into(),
            semantic: "telemetry/semantic.jsonl".into(),
        },
        transcript: Transcript {
            rel_path: "transcript/words.json".into(),
            model: "none".into(),
            engine: "none".into(),
        },
        cursor: CursorStyle {
            visible: false,
            smoothing: 0.5,
            size_scale: 1.0,
            click_ripple: false,
        },
        markers: Vec::new(),
        materials,
        tracks: vec![Track {
            id: "t_main".into(),
            kind: TrackKind::MainVideo,
            segments: vec![Segment {
                id: "s_main".into(),
                anchor: SegmentAnchor::Media {
                    material_id: "m_screen".into(),
                    source: [TimeUs(0), TimeUs(duration_us)],
                    speed: 1.0,
                },
                payload: Payload::Plain,
            }],
        }],
    }
}

fn make_session(duration_us: i64, project_root: Option<std::path::PathBuf>) -> PlaybackSession {
    let dec = DummyDecoder(DecoderInfo {
        width: 2,
        height: 2,
        duration_us,
    });
    let engine = PlaybackEngine::new(Box::new(dec));
    let samples: Arc<[f32]> = Arc::from(vec![0.0_f32; 48_000]);
    let clock = lumen_media::AudioClock::start(samples, 48_000, true).expect("clock starts");
    let pos_handle = clock.position_handle();
    PlaybackSession {
        engine,
        clock,
        duration_us,
        pos_handle,
        project_root,
        muted: true,
        generation: 1,
        last_audio_sig: None,
    }
}

fn make_ir_with_audio() -> ProjectIr {
    let mut ir = make_ir(2_000_000);
    ir.materials.insert(
        "m_mic".into(),
        Material {
            kind: MaterialKind::MicAudio,
            rel_path: "media/mic.wav".into(),
            duration_us: TimeUs(2_000_000),
            origin_us: TimeUs(100),
            width: None,
            height: None,
            sample_rate: Some(48_000),
            channels: Some(1),
            has_cursor_baked: None,
        },
    );
    ir.tracks.push(Track {
        id: "t_audio".into(),
        kind: TrackKind::Audio,
        segments: vec![Segment {
            id: "s_mic".into(),
            anchor: SegmentAnchor::Media {
                material_id: "m_mic".into(),
                source: [TimeUs(0), TimeUs(2_000_000)],
                speed: 1.0,
            },
            payload: Payload::Audio {
                gain_db: 0.0,
                muted: false,
            },
        }],
    });
    ir
}

#[test]
fn sync_audio_from_ir_preserves_pause_and_clamps_position() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut no_root = make_session(1_000_000, None);
    no_root.set_paused(true);
    no_root.seek_to(400_000);
    no_root
        .sync_audio_from_ir(&make_ir(200_000))
        .expect("noop without root");
    assert_eq!(no_root.duration_us(), 1_000_000);
    assert_eq!(no_root.position_us(), 400_000);

    let mut session = make_session(1_000_000, Some(tmp.path().to_path_buf()));
    session.set_paused(true);
    session.seek_to(800_000);
    session
        .sync_audio_from_ir(&make_ir(500_000))
        .expect("sync shrinks and clamps");
    assert!(session.is_paused());
    assert_eq!(session.duration_us(), 500_000);
    assert_eq!(session.position_us(), 500_000);

    session.set_paused(false);
    let t0 = std::time::Instant::now();
    session.seek_to(100_000);
    session
        .sync_audio_from_ir(&make_ir(700_000))
        .expect("sync keeps running state");
    assert!(!session.is_paused());
    assert_eq!(session.duration_us(), 700_000);
    let elapsed_us = t0.elapsed().as_micros() as i64;
    let pos = session.position_us();
    assert!(
        pos >= 90_000 && pos <= 100_000 + elapsed_us + 200_000,
        "expected position near 100_000us (+elapsed {elapsed_us}us), got {pos}us"
    );
}

#[test]
fn audio_projection_signature_tracks_audio_edits_and_ignores_visual_edits() {
    let base = make_ir_with_audio();
    let base_sig = audio_projection_signature(&base);

    let mut aspect_edit = base.clone();
    aspect_edit.canvas.aspect = "9:16".into();
    aspect_edit.canvas.framing_mode = Some(FramingMode::SmartCrop);
    assert_eq!(audio_projection_signature(&aspect_edit), base_sig);

    let mut subtitle_edit = base.clone();
    subtitle_edit.tracks.push(Track {
        id: "t_sub".into(),
        kind: TrackKind::Subtitle,
        segments: vec![Segment {
            id: "sub_1".into(),
            anchor: SegmentAnchor::Derived {
                anchor: SourceAnchor {
                    material_id: "m_screen".into(),
                    source: [TimeUs(0), TimeUs(500_000)],
                    kind: AnchorKind::Source,
                },
            },
            payload: Payload::Subtitle {
                text: "hello".into(),
                words: Vec::new(),
            },
        }],
    });
    assert_eq!(audio_projection_signature(&subtitle_edit), base_sig);

    let mut speed_edit = base.clone();
    if let SegmentAnchor::Media { speed, .. } = &mut speed_edit.tracks[1].segments[0].anchor {
        *speed = 1.5;
    }
    assert_ne!(audio_projection_signature(&speed_edit), base_sig);

    let mut mute_edit = base.clone();
    if let Payload::Audio { muted, .. } = &mut mute_edit.tracks[1].segments[0].payload {
        *muted = true;
    }
    assert_ne!(audio_projection_signature(&mute_edit), base_sig);

    let mut gain_edit = base.clone();
    if let Payload::Audio { gain_db, .. } = &mut gain_edit.tracks[1].segments[0].payload {
        *gain_db = -6.0;
    }
    assert_ne!(audio_projection_signature(&gain_edit), base_sig);

    let mut delete_edit = base.clone();
    delete_edit.tracks[1].segments.clear();
    assert_ne!(audio_projection_signature(&delete_edit), base_sig);

    let mut mic_origin_edit = base.clone();
    mic_origin_edit
        .materials
        .get_mut("m_mic")
        .unwrap()
        .origin_us = TimeUs(250);
    assert_ne!(audio_projection_signature(&mic_origin_edit), base_sig);

    let mut screen_origin_edit = base.clone();
    screen_origin_edit
        .materials
        .get_mut("m_screen")
        .unwrap()
        .origin_us = TimeUs(500);
    assert_ne!(audio_projection_signature(&screen_origin_edit), base_sig);

    let mut mic_path_edit = base.clone();
    mic_path_edit.materials.get_mut("m_mic").unwrap().rel_path = "media/mic2.wav".into();
    assert_ne!(audio_projection_signature(&mic_path_edit), base_sig);
}
