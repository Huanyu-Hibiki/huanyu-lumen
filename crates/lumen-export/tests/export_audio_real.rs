//! Dual-track audio mixing unit test + real MP4 export with mixed AAC audio.

use std::collections::BTreeMap;
use std::f32::consts::TAU;
#[cfg(any(windows, target_os = "macos"))]
use std::path::Path;
use std::path::PathBuf;

use lumen_export::export_audio::mix_project_audio;
use lumen_ir::{
    AnchorKind, Background, BackgroundKind, Canvas, CursorStyle, Material, MaterialKind, Payload,
    ProjectIr, Segment, SegmentAnchor, SourceAnchor, Telemetry, TimeUs, Track, TrackKind,
    Transcript,
};

fn build_wav_mono_s16(sample_rate: u32, frames: usize, freq_hz: f32, amp: f32) -> Vec<u8> {
    let data_len = (frames * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data_len as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16_u32.to_le_bytes());
    wav.extend_from_slice(&1_u16.to_le_bytes());
    wav.extend_from_slice(&1_u16.to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    wav.extend_from_slice(&2_u16.to_le_bytes());
    wav.extend_from_slice(&16_u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    for i in 0..frames {
        let t = i as f32 / sample_rate as f32;
        let s = ((TAU * freq_hz * t).sin() * amp * 32_767.0)
            .clamp(-32_767.0, 32_767.0)
            .round() as i16;
        wav.extend_from_slice(&s.to_le_bytes());
    }
    wav
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lumen-export-audio-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("media")).expect("create media dir");
    dir
}

fn make_audio_ir_for_duration(
    duration_us: i64,
    mic_muted: bool,
    mic_gain_db: f32,
    sys_muted: bool,
    sys_gain_db: f32,
) -> ProjectIr {
    let mut materials = BTreeMap::new();
    materials.insert(
        "m_screen".into(),
        Material {
            kind: MaterialKind::ScreenVideo,
            rel_path: "media/screen.mp4".into(),
            duration_us: TimeUs(duration_us),
            origin_us: TimeUs(0),
            width: Some(320),
            height: Some(180),
            sample_rate: None,
            channels: None,
            has_cursor_baked: Some(false),
        },
    );
    materials.insert(
        "m_mic".into(),
        Material {
            kind: MaterialKind::MicAudio,
            rel_path: "media/mic.wav".into(),
            duration_us: TimeUs(duration_us),
            origin_us: TimeUs(0),
            width: None,
            height: None,
            sample_rate: Some(48_000),
            channels: Some(1),
            has_cursor_baked: None,
        },
    );
    materials.insert(
        "m_system".into(),
        Material {
            kind: MaterialKind::SystemAudio,
            rel_path: "media/system.wav".into(),
            duration_us: TimeUs(duration_us),
            origin_us: TimeUs(0),
            width: None,
            height: None,
            sample_rate: Some(48_000),
            channels: Some(1),
            has_cursor_baked: None,
        },
    );
    ProjectIr {
        schema_version: 2,
        project_id: "proj_audio_test".into(),
        canvas: Canvas {
            width: 320,
            height: 180,
            fps: 60,
            aspect: "16:9".into(),
            background: Background {
                kind: BackgroundKind::Gradient,
                angle_deg: 135,
                stops: vec!["#0d1117".into(), "#0d1117".into()],
            },
            padding_ratio: 0.0,
            corner_radius_px: 0.0,
            shadow_intensity: 0.0,
            framing_mode: None,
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
        tracks: vec![
            Track {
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
            },
            Track {
                id: "t_mic".into(),
                kind: TrackKind::Audio,
                segments: vec![Segment {
                    id: "s_mic".into(),
                    anchor: SegmentAnchor::Media {
                        material_id: "m_mic".into(),
                        source: [TimeUs(0), TimeUs(duration_us)],
                        speed: 1.0,
                    },
                    payload: Payload::Audio {
                        gain_db: mic_gain_db,
                        muted: mic_muted,
                    },
                }],
            },
            Track {
                id: "t_sys".into(),
                kind: TrackKind::Audio,
                segments: vec![Segment {
                    id: "s_sys".into(),
                    anchor: SegmentAnchor::Media {
                        material_id: "m_system".into(),
                        source: [TimeUs(0), TimeUs(duration_us)],
                        speed: 1.0,
                    },
                    payload: Payload::Audio {
                        gain_db: sys_gain_db,
                        muted: sys_muted,
                    },
                }],
            },
            Track {
                id: "t_zoom".into(),
                kind: TrackKind::Zoom,
                segments: vec![Segment {
                    id: "s_z".into(),
                    anchor: SegmentAnchor::Derived {
                        anchor: SourceAnchor {
                            kind: AnchorKind::Source,
                            material_id: "m_screen".into(),
                            source: [TimeUs(0), TimeUs(duration_us.min(100_000))],
                        },
                    },
                    payload: Payload::Zoom {
                        rect: [0.0, 0.0, 1.0, 1.0],
                        scale: 1.0,
                        easing_in_us: TimeUs(0),
                        easing_out_us: TimeUs(0),
                        origin: lumen_ir::ZoomOrigin::SemanticAuto,
                    },
                }],
            },
        ],
    }
}

fn make_audio_ir(
    mic_muted: bool,
    mic_gain_db: f32,
    sys_muted: bool,
    sys_gain_db: f32,
) -> ProjectIr {
    make_audio_ir_for_duration(500_000, mic_muted, mic_gain_db, sys_muted, sys_gain_db)
}

#[test]
fn mix_project_audio_respects_mute_and_gain_db() {
    let dir = temp_dir("unit");
    std::fs::write(
        dir.join("media/mic.wav"),
        build_wav_mono_s16(48_000, 24_000, 440.0, 0.5),
    )
    .expect("write mic.wav");
    std::fs::write(
        dir.join("media/system.wav"),
        build_wav_mono_s16(48_000, 24_000, 880.0, 0.5),
    )
    .expect("write system.wav");

    let muted_ir = make_audio_ir(true, 0.0, true, 0.0);
    assert!(mix_project_audio(&dir, &muted_ir, 500_000).is_none());

    let mic_only_ir = make_audio_ir(false, -6.0, true, 0.0);
    let mixed = mix_project_audio(&dir, &mic_only_ir, 500_000).expect("audible mix");
    assert_eq!(mixed.sample_rate, 48_000);
    assert_eq!(mixed.channels, 2);
    assert_eq!(mixed.pcm_s16.len(), 24_000 * 2);
    let peak = mixed
        .pcm_s16
        .iter()
        .map(|s| s.unsigned_abs())
        .max()
        .unwrap_or(0);
    // 0.5 * 10^(-6/20) ~= 0.25 -> ~8230
    assert!((6_500..=10_000).contains(&peak), "unexpected peak {peak}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(any(windows, target_os = "macos"))]
fn write_synth_screen_mp4_frames(path: &Path, frames: u32) {
    use lumen_media::{EncoderConfig, open_video_encoder};
    let width = 320_u32;
    let height = 180_u32;
    let cfg = EncoderConfig {
        width,
        height,
        fps: 60,
        bitrate_bps: 1_500_000,
    };
    let mut enc = open_video_encoder(path, cfg, None).expect("create screen encoder");
    let y_len = (width * height) as usize;
    let mut nv12 = vec![128_u8; y_len + y_len / 2];
    for idx in 0..frames {
        nv12[..y_len].fill(60_u8.wrapping_add(idx as u8));
        enc.write_frame((i64::from(idx) * 1_000_000) / 60, &nv12)
            .expect("write screen frame");
    }
    enc.finalize().expect("finalize screen mp4");
}

#[cfg(any(windows, target_os = "macos"))]
fn write_synth_screen_mp4(path: &Path) {
    write_synth_screen_mp4_frames(path, 30);
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn export_project_muxes_dual_track_audio_into_mp4_and_keeps_ssim() {
    let dir = temp_dir("real");
    write_synth_screen_mp4(&dir.join("media/screen.mp4"));
    std::fs::write(
        dir.join("media/mic.wav"),
        build_wav_mono_s16(48_000, 24_000, 440.0, 0.4),
    )
    .expect("write mic.wav");
    std::fs::write(
        dir.join("media/system.wav"),
        build_wav_mono_s16(48_000, 24_000, 880.0, 0.4),
    )
    .expect("write system.wav");

    let ir = make_audio_ir(false, -3.0, true, 0.0);
    let out = dir.join("out.mp4");
    let res = lumen_export::export_project::export_project(&dir, &ir, &out, 4_000_000)
        .expect("export_project with audio");
    assert!(res.has_audio);
    assert!(
        res.ssim_frame0 >= 0.995,
        "expected ssim >= 0.995, got {}",
        res.ssim_frame0
    );
    let bytes = std::fs::read(&out).expect("read exported MP4");
    assert!(
        lumen_media::mp4_has_audio_track(&bytes),
        "exported MP4 must contain an AAC `soun` track"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn export_project_flushes_sub_chunk_and_partial_tail_audio_cleanly() {
    for (tag, duration_us, video_frames, audio_frames) in [
        // Sub-chunk (< 4800 frames = 100 ms): flushed exclusively via `flush_remaining`.
        ("subchunk", 80_000_i64, 5_u32, 3_840_usize),
        // Non-multiple of 4800 frames (350 ms = 3 full chunks + 2400 tail frames).
        ("partial", 350_000_i64, 21_u32, 16_800_usize),
    ] {
        let dir = temp_dir(tag);
        write_synth_screen_mp4_frames(&dir.join("media/screen.mp4"), video_frames);
        std::fs::write(
            dir.join("media/mic.wav"),
            build_wav_mono_s16(48_000, audio_frames, 440.0, 0.35),
        )
        .expect("write mic.wav");
        std::fs::write(
            dir.join("media/system.wav"),
            build_wav_mono_s16(48_000, audio_frames, 880.0, 0.25),
        )
        .expect("write system.wav");

        let ir = make_audio_ir_for_duration(duration_us, false, 0.0, false, -6.0);
        let out = dir.join("out.mp4");
        let res = lumen_export::export_project::export_project(&dir, &ir, &out, 4_000_000)
            .unwrap_or_else(|e| panic!("export_project ({tag}) failed: {e}"));
        assert!(res.has_audio, "{tag}: expected has_audio");
        assert!(
            res.ssim_frame0 >= 0.995,
            "{tag}: expected ssim >= 0.995, got {}",
            res.ssim_frame0
        );
        let bytes = std::fs::read(&out).expect("read exported MP4");
        assert!(
            lumen_media::mp4_has_audio_track(&bytes),
            "{tag}: exported MP4 must contain an AAC `soun` track"
        );
        let mp4_dur_us = lumen_media::mp4_duration_us(&bytes).expect("mp4 duration");
        let diff_us = (mp4_dur_us - duration_us).abs();
        assert!(
            diff_us <= 80_000,
            "{tag}: mp4 duration {mp4_dur_us}us drifted >80ms from target {duration_us}us"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
