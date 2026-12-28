//! V2-5 parity tests: shared dual-track variable-speed mono mixer in
//! `lumen-media` vs `lumen-export` stereo s16 export (preview ≡ export).

use std::collections::BTreeMap;
use std::path::PathBuf;

use lumen_export::export_audio::{mix_project_audio, mix_project_audio_mono};
use lumen_ir::{
    Background, BackgroundKind, Canvas, CursorStyle, Material, MaterialKind, Payload, ProjectIr,
    Segment, SegmentAnchor, Telemetry, TimeUs, Track, TrackKind, Transcript,
};
use lumen_media::{AudioMixClip, PcmMono, mix_clips_mono, mono_f32_to_stereo_s16};

fn build_wav_mono_s16_from_samples(sample_rate: u32, samples: &[f32]) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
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
    for &sample in samples {
        let q = (sample.clamp(-1.0, 1.0) * 32_767.0).round() as i16;
        wav.extend_from_slice(&q.to_le_bytes());
    }
    wav
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "lumen-audio-mix-parity-{tag}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("media")).expect("create media dir");
    dir
}

fn mat(
    kind: MaterialKind,
    rel_path: &str,
    duration_us: i64,
    origin_us: i64,
    video: Option<(u32, u32)>,
) -> Material {
    Material {
        kind,
        rel_path: rel_path.into(),
        duration_us: TimeUs(duration_us),
        origin_us: TimeUs(origin_us),
        width: video.map(|v| v.0),
        height: video.map(|v| v.1),
        sample_rate: video.is_none().then_some(48_000),
        channels: video.is_none().then_some(1),
        has_cursor_baked: video.is_some().then_some(false),
    }
}

fn audio_track(
    id: &str,
    mat_id: &str,
    src_end: i64,
    speed: f64,
    gain_db: f32,
    muted: bool,
) -> Track {
    Track {
        id: id.into(),
        kind: TrackKind::Audio,
        segments: vec![Segment {
            id: format!("s_{id}"),
            anchor: SegmentAnchor::Media {
                material_id: mat_id.into(),
                source: [TimeUs(0), TimeUs(src_end)],
                speed,
            },
            payload: Payload::Audio { gain_db, muted },
        }],
    }
}

#[allow(clippy::too_many_arguments)]
fn make_dual_track_ir(
    duration_us: i64,
    screen_origin_us: i64,
    mic_origin_us: i64,
    mic_speed: f64,
    mic_gain_db: f32,
    mic_muted: bool,
    sys_origin_us: i64,
    sys_speed: f64,
    sys_gain_db: f32,
    sys_muted: bool,
) -> ProjectIr {
    let mic_src_end = ((duration_us as f64) * mic_speed).round() as i64;
    let sys_src_end = ((duration_us as f64) * sys_speed).round() as i64;
    let mut materials = BTreeMap::new();
    materials.insert(
        "m_screen".into(),
        mat(
            MaterialKind::ScreenVideo,
            "media/screen.mp4",
            duration_us,
            screen_origin_us,
            Some((320, 180)),
        ),
    );
    materials.insert(
        "m_mic".into(),
        mat(
            MaterialKind::MicAudio,
            "media/mic.wav",
            mic_src_end.max(duration_us),
            mic_origin_us,
            None,
        ),
    );
    materials.insert(
        "m_system".into(),
        mat(
            MaterialKind::SystemAudio,
            "media/system.wav",
            sys_src_end.max(duration_us),
            sys_origin_us,
            None,
        ),
    );
    ProjectIr {
        schema_version: 2,
        project_id: "proj_parity".into(),
        canvas: Canvas {
            width: 320,
            height: 180,
            fps: 60,
            aspect: "16:9".into(),
            framing_mode: None,
            background: Background {
                kind: BackgroundKind::Gradient,
                angle_deg: 135,
                stops: vec!["#0d1117".into(), "#0d1117".into()],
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
            audio_track(
                "t_mic",
                "m_mic",
                mic_src_end,
                mic_speed,
                mic_gain_db,
                mic_muted,
            ),
            audio_track(
                "t_sys",
                "m_system",
                sys_src_end,
                sys_speed,
                sys_gain_db,
                sys_muted,
            ),
        ],
    }
}

#[test]
fn mix_clips_mono_handles_speed_gain_clamping_and_invalid_inputs() {
    // Ramp of 5 samples at 100 Hz: 0.0, 0.2, 0.4, 0.6, 0.8 (40 ms span).
    let ramp = PcmMono {
        sample_rate: 100,
        samples: vec![0.0, 0.2, 0.4, 0.6, 0.8],
    };
    let clip = |timeline_start_us, timeline_end_us, speed, gain_db, pcm| AudioMixClip {
        timeline_start_us,
        timeline_end_us,
        source_start_us: 0,
        speed,
        gain_db,
        pcm,
    };
    // 0.5x speed over 40 ms -> reads indices 0.0, 0.5, 1.0, 1.5 -> 0.0, 0.1, 0.2, 0.3.
    let half = mix_clips_mono(&[clip(0, 40_000, 0.5, 0.0, &ramp)], 40_000, 100);
    assert_eq!(half.len(), 4);
    for (got, want) in half.iter().zip([0.0_f32, 0.1, 0.2, 0.3]) {
        assert!((got - want).abs() < 1e-5, "0.5x got {got}, want {want}");
    }

    // 2.0x speed over 30 ms -> reads indices 0.0, 2.0, 4.0 -> 0.0, 0.4, 0.8.
    let double = mix_clips_mono(&[clip(0, 30_000, 2.0, 0.0, &ramp)], 30_000, 100);
    assert_eq!(double.len(), 3);
    for (got, want) in double.iter().zip([0.0_f32, 0.4, 0.8]) {
        assert!((got - want).abs() < 1e-5, "2.0x got {got}, want {want}");
    }

    // +6 dB (~1.995x) on 0.8 summed with 0.8 clamps strictly to [-1.0, 1.0].
    let loud = PcmMono {
        sample_rate: 100,
        samples: vec![0.8, -0.8],
    };
    let clamped = mix_clips_mono(
        &[
            clip(0, 20_000, 1.0, 6.0, &loud),
            clip(0, 20_000, 1.0, 0.0, &loud),
        ],
        20_000,
        100,
    );
    assert_eq!(clamped, vec![1.0, -1.0]);

    // Invalid inputs must never panic or produce NaN.
    let empty_pcm = PcmMono {
        sample_rate: 48_000,
        samples: vec![],
    };
    let zero_rate = PcmMono {
        sample_rate: 0,
        samples: vec![0.5, 0.5],
    };
    assert!(mix_clips_mono(&[], 0, 48_000).is_empty());
    assert!(mix_clips_mono(&[], 10_000, 0).is_empty());
    let safe = mix_clips_mono(
        &[
            clip(0, 20_000, 0.0, 0.0, &ramp),
            clip(0, 20_000, -1.0, 0.0, &ramp),
            clip(20_000, 10_000, 1.0, 0.0, &ramp),
            clip(0, 20_000, 1.0, 0.0, &empty_pcm),
            clip(0, 20_000, 1.0, 0.0, &zero_rate),
        ],
        20_000,
        100,
    );
    assert_eq!(safe, vec![0.0, 0.0]);
}

#[test]
fn dual_track_origin_speed_mute_gain_and_preview_export_exact_parity() {
    let dir = temp_dir("parity");
    // 4800 frames = 100 ms @ 48 kHz; write 9600 frames so 2.0x stays in range.
    let rate = 48_000_u32;
    let mic_samples: Vec<f32> = (0..9_600)
        .map(|i| if i < 2_400 { 0.0 } else { 0.4 })
        .collect();
    let sys_samples: Vec<f32> = (0..9_600)
        .map(|i| if i < 4_800 { 0.25 } else { 0.75 })
        .collect();
    std::fs::write(
        dir.join("media/mic.wav"),
        build_wav_mono_s16_from_samples(rate, &mic_samples),
    )
    .expect("write mic.wav");
    std::fs::write(
        dir.join("media/system.wav"),
        build_wav_mono_s16_from_samples(rate, &sys_samples),
    )
    .expect("write system.wav");

    // Screen starts at 50 ms; mic started at 0 ms (delta = +50 ms = +2400 samples),
    // system started at 50 ms (delta = 0). Mic runs at 0.5x, system runs at 2.0x.
    // Mic gain +6 dB boosts 0.4 to ~0.798; system 0.75 sums to ~1.548 -> clamped to 1.0!
    let ir = make_dual_track_ir(100_000, 50_000, 0, 0.5, 6.0, false, 50_000, 2.0, 0.0, false);
    let (mono_rate, mono) = mix_project_audio_mono(&dir, &ir, 100_000).expect("mono mix");
    let export = mix_project_audio(&dir, &ir, 100_000).expect("export mix");
    assert_eq!(mono_rate, 48_000);
    assert_eq!(export.sample_rate, mono_rate);
    assert_eq!(export.channels, 2);
    assert_eq!(mono.len(), 4_800);
    // Exact sample-for-sample parity between preview mono -> stereo s16 and export!
    assert_eq!(mono_f32_to_stereo_s16(&mono), export.pcm_s16);
    // Early sample (offset 0): mic reads 2400 (0.4 * +6dB ~= 0.798), sys reads 0 (0.25) -> clamped 1.0.
    assert_eq!(mono[0], 1.0);
    assert!(mono.iter().all(|&s| (-1.0..=1.0).contains(&s)));

    // Single-track mute: mute mic, keep system at 2.0x, 0 dB.
    let sys_only_ir =
        make_dual_track_ir(100_000, 50_000, 0, 0.5, 6.0, true, 50_000, 2.0, 0.0, false);
    let (_, sys_mono) = mix_project_audio_mono(&dir, &sys_only_ir, 100_000).expect("sys only");
    let sys_export = mix_project_audio(&dir, &sys_only_ir, 100_000).expect("sys export");
    assert_eq!(mono_f32_to_stereo_s16(&sys_mono), sys_export.pcm_s16);
    // At offset 1000 @ 2.0x -> source index 2000 (< 4800 -> 0.25).
    assert!((sys_mono[1_000] - 0.25).abs() < 0.002);
    // At offset 3000 @ 2.0x -> source index 6000 (>= 4800 -> 0.75).
    assert!((sys_mono[3_000] - 0.75).abs() < 0.002);

    // All tracks muted -> None.
    let all_muted_ir =
        make_dual_track_ir(100_000, 50_000, 0, 0.5, 0.0, true, 50_000, 2.0, 0.0, true);
    assert!(mix_project_audio_mono(&dir, &all_muted_ir, 100_000).is_none());
    assert!(mix_project_audio(&dir, &all_muted_ir, 100_000).is_none());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sixty_second_dual_track_mono_buffer_fits_memory_bound() {
    let rate = 48_000_u32;
    let duration_us = 60_000_000_i64;
    let clip_len = 48_000 * 60;
    let mic = PcmMono {
        sample_rate: rate,
        samples: vec![0.25_f32; clip_len],
    };
    let sys = PcmMono {
        sample_rate: rate,
        samples: vec![0.25_f32; clip_len],
    };
    let mixed = mix_clips_mono(
        &[
            AudioMixClip {
                timeline_start_us: 0,
                timeline_end_us: duration_us,
                source_start_us: 0,
                speed: 1.0,
                gain_db: 0.0,
                pcm: &mic,
            },
            AudioMixClip {
                timeline_start_us: 0,
                timeline_end_us: duration_us,
                source_start_us: 0,
                speed: 1.0,
                gain_db: 0.0,
                pcm: &sys,
            },
        ],
        duration_us,
        rate,
    );
    let bytes = mixed.len() * std::mem::size_of::<f32>();
    assert_eq!(mixed.len(), clip_len);
    assert!(
        bytes <= 12 * 1024 * 1024,
        "60s 48kHz mono f32 buffer exceeded 12 MiB: {bytes} bytes"
    );
    assert!((mixed[0] - 0.5).abs() < 1e-6);
}
