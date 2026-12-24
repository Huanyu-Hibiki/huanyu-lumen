//! Cross-platform seam contract tests for ISO BMFF inspection (`mp4_inspect`)
//! and the platform-agnostic encoder factory (`open_video_encoder` +
//! `AudioEncoderConfig`). Expected values come from literal ISO BMFF byte
//! layouts (ISO/IEC 14496-12), not from recomputing via production helpers.

#[cfg(not(any(windows, target_os = "macos")))]
use lumen_media::open_video_encoder;
use lumen_media::{
    AudioEncoderConfig, EncoderConfig, EncoderError, NullEncoder, VideoEncoder,
    mp4_duration_seconds, mp4_has_audio_track, mp4_top_level_boxes,
};

fn mp4_box(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let size = (8 + payload.len()) as u32;
    let mut out = Vec::with_capacity(size as usize);
    out.extend_from_slice(&size.to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(payload);
    out
}

fn minimal_mp4(timescale: u32, duration: u32, include_audio_trak: bool) -> Vec<u8> {
    let ftyp = mp4_box(b"ftyp", b"isom\0\0\x02\0isommp41");

    // ISO/IEC 14496-12 §8.2.2 mvhd v0: version(1) + flags(3) + ctime(4) + mtime(4)
    // + timescale(4) + duration(4) = 20 bytes minimum.
    let mut mvhd_payload = vec![0_u8; 20];
    mvhd_payload[12..16].copy_from_slice(&timescale.to_be_bytes());
    mvhd_payload[16..20].copy_from_slice(&duration.to_be_bytes());
    let mut moov_children = mp4_box(b"mvhd", &mvhd_payload);

    if include_audio_trak {
        // hdlr box: version/flags(4) + pre_defined(4) + handler_type("soun", 4) = 12 bytes
        let mut hdlr_payload = vec![0_u8; 12];
        hdlr_payload[8..12].copy_from_slice(b"soun");
        let mdia = mp4_box(b"mdia", &mp4_box(b"hdlr", &hdlr_payload));
        let trak = mp4_box(b"trak", &mdia);
        moov_children.extend_from_slice(&trak);
    }

    let mut mp4 = ftyp;
    mp4.extend_from_slice(&mp4_box(b"moov", &moov_children));
    mp4
}

#[test]
fn mp4_inspect_parses_boxes_duration_and_audio_track_cross_platform() {
    let silent = minimal_mp4(1_000, 2_500, false);
    let boxes = mp4_top_level_boxes(&silent);
    assert_eq!(boxes.len(), 2);
    assert_eq!(&boxes[0].0, b"ftyp");
    assert_eq!(&boxes[1].0, b"moov");
    assert_eq!(mp4_duration_seconds(&silent), Some(2.5));
    assert!(!mp4_has_audio_track(&silent));

    let with_audio = minimal_mp4(48_000, 96_000, true);
    assert_eq!(mp4_duration_seconds(&with_audio), Some(2.0));
    assert!(mp4_has_audio_track(&with_audio));
}

#[test]
fn audio_encoder_config_validates_allowed_parameters() {
    assert!(AudioEncoderConfig::stereo_48k().validate().is_ok());

    let bad_rate = AudioEncoderConfig {
        sample_rate: 22_050,
        channels: 2,
        bitrate_bps: 192_000,
    };
    assert!(bad_rate.validate().is_err());

    let bad_channels = AudioEncoderConfig {
        sample_rate: 48_000,
        channels: 6,
        bitrate_bps: 192_000,
    };
    assert!(bad_channels.validate().is_err());
}

#[test]
fn video_encoder_seam_exposes_backend_label_and_audio_default() {
    let mut null = NullEncoder::new(EncoderConfig {
        width: 64,
        height: 64,
        fps: 30,
        bitrate_bps: 500_000,
    });
    assert_eq!(null.backend_label(), "null-encoder");
    assert!(matches!(
        null.write_audio_pcm_s16(0, &[0, 0]),
        Err(EncoderError::Unsupported(_))
    ));
}

#[cfg(not(any(windows, target_os = "macos")))]
#[test]
fn open_video_encoder_reports_unsupported_on_other_platforms() {
    let tmp = tempfile::tempdir().unwrap();
    let res = open_video_encoder(
        &tmp.path().join("out.mp4"),
        EncoderConfig {
            width: 64,
            height: 64,
            fps: 30,
            bitrate_bps: 500_000,
        },
        None,
    );
    assert!(matches!(res, Err(EncoderError::Unsupported(_))));
}
