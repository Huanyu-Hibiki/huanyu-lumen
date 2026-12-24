//! macOS VideoToolbox + AVFoundation hardware codec & passthrough remuxer
//! contract tests (M3-2 slice ②).

#![cfg(target_os = "macos")]

use std::f32::consts::TAU;
use std::path::Path;

use lumen_media::{
    AudioEncoderConfig, EncoderConfig, MacAvfRemuxer, Mp4Remuxer, mp4_duration_seconds,
    mp4_has_audio_track, mp4_top_level_boxes, open_decoder, open_video_encoder,
};

fn solid_nv12(width: usize, height: usize, luma: u8) -> Vec<u8> {
    let y_len = width * height;
    let mut buf = vec![128_u8; y_len * 3 / 2];
    buf[..y_len].fill(luma);
    buf
}

fn mean_luma(y: &[u8], width: usize, height: usize, stride: usize) -> f64 {
    let mut sum = 0_u64;
    for row in 0..height {
        let start = row * stride;
        for &px in &y[start..start + width] {
            sum += u64::from(px);
        }
    }
    sum as f64 / (width * height) as f64
}

fn encode_solid_mp4(path: &Path, width: u32, height: u32, fps: u32, frames: usize, luma: u8) {
    let cfg = EncoderConfig {
        width,
        height,
        fps,
        bitrate_bps: 4_000_000,
    };
    let mut enc = open_video_encoder(path, cfg, None).expect("open MacVtEncoder");
    let nv12 = solid_nv12(width as usize, height as usize, luma);
    for i in 0..frames {
        let pts_us = (i as i64 * 1_000_000) / i64::from(fps);
        enc.write_frame(pts_us, &nv12).expect("write video frame");
    }
    enc.finalize().expect("finalize mp4");
}

#[test]
fn mac_vt_encodes_h264_and_aac_decodes_sequential_and_seeks_accurately() {
    let dir = tempfile::tempdir().expect("tempdir");
    let out = dir.path().join("vt_muxed.mp4");
    let width = 320_u32;
    let height = 180_u32;
    let fps = 60_u32;
    let frames = 60_usize; // 1.0 s

    let v_cfg = EncoderConfig {
        width,
        height,
        fps,
        bitrate_bps: 4_000_000,
    };
    let a_cfg = AudioEncoderConfig::stereo_48k();
    let mut enc = open_video_encoder(&out, v_cfg, Some(a_cfg)).expect("create VT encoder + AAC");
    assert!(
        enc.backend_label().contains("videotoolbox"),
        "expected videotoolbox backend label, got {}",
        enc.backend_label()
    );

    let dark = solid_nv12(width as usize, height as usize, 40);
    let bright = solid_nv12(width as usize, height as usize, 210);
    for i in 0..frames {
        let pts_us = (i as i64 * 1_000_000) / i64::from(fps);
        let frame = if i < 30 { &dark } else { &bright };
        enc.write_frame(pts_us, frame).expect("write frame");
    }

    // Write 1.0s of 48 kHz stereo 440 Hz sine wave in 100 ms chunks.
    let chunk_frames = 4_800_usize;
    for chunk_idx in 0..10_usize {
        let mut pcm = Vec::with_capacity(chunk_frames * 2);
        let base = chunk_idx * chunk_frames;
        for f in 0..chunk_frames {
            let t = (base + f) as f32 / 48_000.0;
            let s = ((TAU * 440.0 * t).sin() * 12_000.0) as i16;
            pcm.push(s);
            pcm.push(s);
        }
        let pts_us = chunk_idx as i64 * 100_000;
        enc.write_audio_pcm_s16(pts_us, &pcm)
            .expect("write AAC PCM chunk");
    }
    enc.finalize().expect("finalize muxed mp4");

    let bytes = std::fs::read(&out).expect("read encoded mp4");
    let boxes = mp4_top_level_boxes(&bytes);
    assert!(boxes.iter().any(|(k, _, _)| k == b"ftyp"));
    assert!(boxes.iter().any(|(k, _, _)| k == b"moov"));
    assert!(boxes.iter().any(|(k, _, _)| k == b"mdat"));
    let dur_s = mp4_duration_seconds(&bytes).expect("mvhd duration");
    assert!(
        (dur_s - 1.0).abs() < 0.12,
        "expected ~1.0s mp4 duration, got {dur_s}"
    );
    assert!(
        mp4_has_audio_track(&bytes),
        "expected AAC `soun` track in muxed mp4"
    );

    let mut dec = open_decoder(&out).expect("open MacVtDecoder");
    assert_eq!(dec.info().width, width);
    assert_eq!(dec.info().height, height);
    assert!((dec.info().duration_us - 1_000_000).abs() < 120_000);

    let mut count = 0_usize;
    let mut first_luma = 0.0_f64;
    let mut late_luma = 0.0_f64;
    let mut last_pts = -1_i64;
    while let Some(frame) = dec.read_sequential().expect("read_sequential") {
        assert!(
            frame.pts_us >= last_pts,
            "PTS must be monotonic: {} < {}",
            frame.pts_us,
            last_pts
        );
        last_pts = frame.pts_us;
        let luma = mean_luma(
            &frame.y,
            frame.width as usize,
            frame.height as usize,
            frame.y_stride as usize,
        );
        if count == 0 {
            first_luma = luma;
        }
        if count == 45 {
            late_luma = luma;
        }
        count += 1;
    }
    assert!(count >= 58, "expected ~60 decoded frames, got {count}");
    assert!(
        (first_luma - 40.0).abs() <= 5.0,
        "BT.709 limited-range luma drifted at frame 0: expected ~40, got {first_luma}"
    );
    assert!(
        (late_luma - 210.0).abs() <= 5.0,
        "BT.709 limited-range luma drifted at frame 45: expected ~210, got {late_luma}"
    );

    // Seek to 0.75s (bright half) and verify luma & PTS.
    let sought = dec.seek_and_read(750_000).expect("seek_and_read 750ms");
    let sought_luma = mean_luma(
        &sought.y,
        sought.width as usize,
        sought.height as usize,
        sought.y_stride as usize,
    );
    assert!(
        (sought_luma - 210.0).abs() <= 6.0,
        "sought frame at 750ms should be bright (~210), got {sought_luma} (pts={})",
        sought.pts_us
    );
}

#[test]
fn mac_avf_remuxer_concatenates_two_segments_losslessly() {
    let dir = tempfile::tempdir().expect("tempdir");
    let seg0 = dir.path().join("seg-000.mp4");
    let seg1 = dir.path().join("seg-001.mp4");
    let merged = dir.path().join("merged.mp4");

    encode_solid_mp4(&seg0, 320, 180, 30, 15, 50); // 0.5 s dark
    encode_solid_mp4(&seg1, 320, 180, 30, 15, 200); // 0.5 s bright

    let remuxer = MacAvfRemuxer;
    let report = remuxer
        .concat_stream_copy(&[seg0, seg1], &merged)
        .expect("AVFoundation passthrough concat");
    assert_eq!(report.segments_merged, 2);
    assert!(
        (report.duration_us - 1_000_000).abs() < 150_000,
        "expected ~1s merged duration, got {}",
        report.duration_us
    );

    let mut dec = open_decoder(&merged).expect("open merged mp4");
    let early = dec.seek_and_read(100_000).expect("seek 100ms");
    let late = dec.seek_and_read(750_000).expect("seek 750ms");
    let l_early = mean_luma(
        &early.y,
        early.width as usize,
        early.height as usize,
        early.y_stride as usize,
    );
    let l_late = mean_luma(
        &late.y,
        late.width as usize,
        late.height as usize,
        late.y_stride as usize,
    );
    assert!(
        (l_early - 50.0).abs() <= 6.0,
        "merged segment 0 luma mismatch: {l_early}"
    );
    assert!(
        (l_late - 200.0).abs() <= 6.0,
        "merged segment 1 luma mismatch: {l_late}"
    );
}

#[test]
fn mac_vt_encoder_rejects_odd_dimensions_and_zero_fps() {
    let dir = tempfile::tempdir().expect("tempdir");
    let odd = EncoderConfig {
        width: 321,
        height: 180,
        fps: 30,
        bitrate_bps: 1_000_000,
    };
    assert!(
        lumen_media::MacVtEncoder::create(&dir.path().join("odd.mp4"), odd).is_err(),
        "odd dimensions must be rejected by MacVtEncoder"
    );
    let zero_fps = EncoderConfig {
        width: 320,
        height: 180,
        fps: 0,
        bitrate_bps: 1_000_000,
    };
    assert!(
        lumen_media::MacVtEncoder::create(&dir.path().join("zero_fps.mp4"), zero_fps).is_err(),
        "zero fps must be rejected by MacVtEncoder"
    );
}

#[test]
fn mac_vt_encoder_supports_interleaved_video_and_audio_writes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mp4 = dir.path().join("interleaved.mp4");
    let vcfg = EncoderConfig {
        width: 320,
        height: 180,
        fps: 60,
        bitrate_bps: 1_500_000,
    };
    let acfg = AudioEncoderConfig::stereo_48k();
    let mut enc = open_video_encoder(&mp4, vcfg, Some(acfg)).expect("open interleaved encoder");

    let frame = vec![128_u8; 320 * 180 * 3 / 2];
    let chunk_frames = 4_800usize; // 100 ms @ 48 kHz
    let pcm = vec![1000_i16; chunk_frames * 2];
    let mut audio_written_us = 0_i64;
    for i in 0..60_i64 {
        let v_pts = (i * 1_000_000) / 60;
        while audio_written_us <= v_pts + 200_000 && audio_written_us < 1_000_000 {
            enc.write_audio_pcm_s16(audio_written_us, &pcm)
                .expect("write interleaved audio");
            audio_written_us += 100_000;
        }
        enc.write_frame(v_pts, &frame)
            .expect("write interleaved video");
    }
    enc.finalize().expect("finalize interleaved mp4");
    assert!(
        lumen_media::mp4_has_audio_track_file(&mp4),
        "interleaved MP4 must contain audio track"
    );
    let dur = lumen_media::mp4_duration_seconds_file(&mp4).expect("interleaved duration");
    assert!(dur >= 0.9, "expected >=0.9s duration, got {dur}");
}

#[cfg(target_os = "macos")]
#[test]
fn export_encoder_is_not_realtime_while_capture_encoder_is() {
    use lumen_media::MacVtEncoder;
    let dir = tempfile::tempdir().unwrap();
    let cfg = EncoderConfig {
        width: 320,
        height: 240,
        fps: 30,
        bitrate_bps: 1_000_000,
    };
    let live =
        MacVtEncoder::create_with_usage(&dir.path().join("live.mp4"), cfg, None, true).unwrap();
    assert!(
        live.is_realtime(),
        "capture encoder may drop samples that fall behind"
    );
    let offline =
        MacVtEncoder::create_with_usage(&dir.path().join("export.mp4"), cfg, None, false).unwrap();
    assert!(
        !offline.is_realtime(),
        "export encoder must keep every sample"
    );
    assert_eq!(offline.dropped_frames(), 0);
}

#[test]
fn mac_vt_decoder_rejects_missing_and_corrupt_files() {
    let dir = tempfile::tempdir().unwrap();
    assert!(open_decoder(&dir.path().join("missing.mp4")).is_err());
    let corrupt = dir.path().join("corrupt.mp4");
    std::fs::write(&corrupt, b"not a valid mp4 container").unwrap();
    assert!(open_decoder(&corrupt).is_err());
}
