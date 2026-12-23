//! Real Windows Media Foundation H.264 + AAC-LC muxing integration test.

#[cfg(windows)]
mod windows_tests {
    use std::f32::consts::TAU;

    use lumen_media::{
        AudioEncoderConfig, EncoderConfig, VideoEncoder, WinMfEncoder, mp4_duration_seconds,
        mp4_has_audio_track, open_decoder,
    };

    #[test]
    fn encodes_h264_plus_aac_audio_mp4_and_reads_back_video() {
        let dir = tempfile::tempdir().expect("tempdir");
        let out = dir.path().join("muxed.mp4");
        let width = 320_u32;
        let height = 180_u32;
        let fps = 60_u32;
        let frames = 30_u32; // 0.5 s
        let v_cfg = EncoderConfig {
            width,
            height,
            fps,
            bitrate_bps: 1_500_000,
        };
        let a_cfg = AudioEncoderConfig::stereo_48k();
        let mut enc = WinMfEncoder::create_with_audio(&out, v_cfg, Some(a_cfg))
            .expect("create MF H.264 + AAC encoder");

        let y_len = (width * height) as usize;
        let uv_len = (width * height / 2) as usize;
        let mut nv12 = vec![128_u8; y_len + uv_len];
        for frame_idx in 0..frames {
            let luma = 32_u8.wrapping_add((frame_idx * 5) as u8);
            nv12[..y_len].fill(luma);
            let pts_us = (i64::from(frame_idx) * 1_000_000) / i64::from(fps);
            enc.write_frame(pts_us, &nv12).expect("write video frame");
        }

        // 0.5 s stereo 48 kHz 440 Hz sine wave (low amplitude, never played aloud).
        let audio_frames = 24_000_usize;
        let mut pcm = Vec::with_capacity(audio_frames * 2);
        for i in 0..audio_frames {
            let t = i as f32 / 48_000.0;
            let sample = ((TAU * 440.0 * t).sin() * 0.25 * 32_767.0).round() as i16;
            pcm.push(sample);
            pcm.push(sample);
        }
        enc.write_audio_pcm_s16(0, &pcm).expect("write audio PCM");
        Box::new(enc).finalize().expect("finalize muxed MP4");

        let bytes = std::fs::read(&out).expect("read muxed MP4");
        assert!(
            mp4_has_audio_track(&bytes),
            "expected MP4 to contain an AAC `soun` track"
        );
        let dur = mp4_duration_seconds(&bytes).expect("mvhd duration");
        assert!(
            (dur - 0.5).abs() <= 0.15,
            "expected duration ~0.5s, got {dur:.3}s"
        );

        let mut dec = open_decoder(&out).expect("open MF decoder on muxed MP4");
        let first = dec
            .read_sequential()
            .expect("decode read")
            .expect("at least one video frame");
        assert_eq!(first.width, width);
        assert_eq!(first.height, height);
    }

    #[test]
    fn mp4_has_audio_track_rejects_video_only_or_truncated_bytes() {
        assert!(!mp4_has_audio_track(&[]));
        assert!(!mp4_has_audio_track(b"not-an-mp4"));
    }
}
