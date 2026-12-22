//! `WinMfEncoder` end to end: real Media Foundation encoding into a real MP4 file
//! (windows-only). The artifact is checked structurally, not by re-encoding with the
//! same code: ISO BMFF box layout, frame-count plausibility and stream properties.

#![cfg(windows)]

use lumen_media::{
    EncoderConfig, EncoderError, NullEncoder, VideoEncoder, WinMfEncoder, mp4_duration_seconds,
    mp4_top_level_boxes,
};

fn config(width: u32, height: u32, fps: u32) -> EncoderConfig {
    EncoderConfig {
        width,
        height,
        fps,
        bitrate_bps: 2_000_000,
    }
}

fn nv12_pattern(width: u32, height: u32, frame_index: u64) -> Vec<u8> {
    let len = (width * height * 3 / 2) as usize;
    (0..len)
        .map(|i| ((i as u64 * 7 + frame_index * 31) % 251) as u8)
        .collect()
}

#[test]
fn encodes_frames_into_a_well_formed_mp4() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("out.mp4");
    let cfg = config(320, 180, 30);
    let mut enc = WinMfEncoder::create(&path, cfg).unwrap();
    for i in 0..30i64 {
        enc.write_frame(i * 33_333, &nv12_pattern(320, 180, i as u64))
            .unwrap();
    }
    Box::new(enc).finalize().unwrap();

    let bytes = std::fs::read(&path).unwrap();
    assert!(bytes.len() > 1_000, "file too small: {} bytes", bytes.len());
    let boxes = mp4_top_level_boxes(&bytes);
    let types: Vec<&[u8]> = boxes.iter().map(|(k, _, _)| k.as_slice()).collect();
    assert_eq!(types.first(), Some(&b"ftyp".as_slice()), "boxes: {types:?}");
    assert!(
        types.contains(&b"moov".as_slice()),
        "moov box missing: {types:?}"
    );
    assert!(
        types.contains(&b"mdat".as_slice()),
        "mdat box missing: {types:?}"
    );
    // Every byte of the file belongs to exactly one top-level box.
    let covered: usize = boxes.iter().map(|(_, _, s)| *s as usize).sum();
    assert_eq!(covered, bytes.len());
    // The MP4 `moov` box names the codec: "avc1" (H.264) must appear in the sample entry.
    assert!(
        bytes.windows(4).any(|w| w == b"avc1"),
        "no avc1 sample description"
    );
    // The container must declare the real presentation length: 30 frames at 30fps = 1s.
    // (An independent mvhd check is what caught a 100x timestamp unit error in M0-3.)
    let duration = mp4_duration_seconds(&bytes).unwrap();
    assert!(
        (duration - 1.0).abs() < 0.05,
        "declared duration {duration}s, expected ~1.0s"
    );
}

#[test]
fn encoder_rejects_bad_frames_and_non_monotonic_timestamps_before_touching_mf() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bad.mp4");
    let cfg = config(64, 64, 30);
    let mut enc = WinMfEncoder::create(&path, cfg).unwrap();
    let frame = nv12_pattern(64, 64, 0);
    assert!(matches!(
        enc.write_frame(0, &frame[..10]),
        Err(EncoderError::BadFrameSize { .. })
    ));
    enc.write_frame(1_000, &frame).unwrap();
    assert!(matches!(
        enc.write_frame(1_000, &frame),
        Err(EncoderError::NonMonotonicPts { .. })
    ));
    Box::new(enc).finalize().unwrap();
}

#[test]
fn null_encoder_validates_the_same_contract() {
    let cfg = config(64, 64, 30);
    let mut enc = NullEncoder::new(cfg);
    let frame = nv12_pattern(64, 64, 0);
    assert!(
        matches!(enc.write_frame(0, &frame[..10]), Err(EncoderError::BadFrameSize { expected, actual, .. }) if expected == 64 * 64 * 3 / 2 && actual == 10)
    );
    // A rejected frame does not advance the timestamp watermark.
    enc.write_frame(1_000, &frame).unwrap();
    assert!(matches!(
        enc.write_frame(5, &frame),
        Err(EncoderError::NonMonotonicPts { .. })
    ));
    enc.write_frame(2_000_000, &frame).unwrap();
    assert_eq!(enc.output(), b"null-encoder:64x64@30fps:2frames\n");
}

#[test]
fn gop_is_one_second_of_frames() {
    assert_eq!(config(1920, 1080, 60).gop_frames(), 60);
    assert_eq!(config(1920, 1080, 30).gop_frames(), 30);
}

#[test]
fn hardware_encoder_reports_backend_and_small_frames_still_succeed() {
    let dir = tempfile::tempdir().unwrap();
    let hd_path = dir.path().join("hd1080p60.mp4");
    let hd_cfg = EncoderConfig {
        width: 1920,
        height: 1080,
        fps: 60,
        bitrate_bps: 24_000_000,
    };
    let mut enc = WinMfEncoder::create(&hd_path, hd_cfg).unwrap();
    let label = enc.backend_label().to_string();
    let is_hw = enc.is_hardware();
    eprintln!("[mf_encoder test] 1080p60 backend={label} is_hardware={is_hw}");
    assert!(!label.is_empty(), "backend_label must not be empty");
    let frame = nv12_pattern(1920, 1080, 0);
    for i in 0..5i64 {
        enc.write_frame(i * 16_666, &frame).unwrap();
    }
    Box::new(enc).finalize().unwrap();

    let bytes = std::fs::read(&hd_path).unwrap();
    let boxes = mp4_top_level_boxes(&bytes);
    let types: Vec<&[u8]> = boxes.iter().map(|(k, _, _)| k.as_slice()).collect();
    assert_eq!(types.first(), Some(&b"ftyp".as_slice()), "boxes: {types:?}");
    assert!(
        types.contains(&b"moov".as_slice()),
        "moov box missing: {types:?}"
    );
    assert!(
        types.contains(&b"mdat".as_slice()),
        "mdat box missing: {types:?}"
    );
    assert!(
        bytes.windows(4).any(|w| w == b"avc1"),
        "no avc1 sample description"
    );

    // Small resolution (64×64) must still succeed via automatic software fallback
    // when the hardware MFT rejects tiny frames.
    let small_path = dir.path().join("small64.mp4");
    let mut small = WinMfEncoder::create(&small_path, config(64, 64, 30)).unwrap();
    eprintln!(
        "[mf_encoder test] 64x64 backend={} is_hardware={}",
        small.backend_label(),
        small.is_hardware()
    );
    assert!(!small.backend_label().is_empty());
    small.write_frame(0, &nv12_pattern(64, 64, 0)).unwrap();
    Box::new(small).finalize().unwrap();
}
