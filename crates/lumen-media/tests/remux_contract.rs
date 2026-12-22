//! Contract tests for lossless MP4 stream-copy remuxing (`MfStreamCopyRemuxer`).

#![cfg(windows)]

use std::path::Path;

use lumen_media::{
    EncoderConfig, FrameDecoder, MfStreamCopyRemuxer, Mp4Remuxer, VideoEncoder, WinMfEncoder,
    mp4_duration_seconds, mp4_top_level_boxes, open_decoder,
};

fn solid_nv12(width: usize, height: usize, luma: u8) -> Vec<u8> {
    let y_len = width * height;
    let mut buf = vec![128_u8; y_len * 3 / 2];
    buf[..y_len].fill(luma);
    buf
}

fn encode_solid_segment(path: &Path, width: u32, height: u32, fps: u32, frames: usize, luma: u8) {
    let mut enc = WinMfEncoder::create(
        path,
        EncoderConfig {
            width,
            height,
            fps,
            bitrate_bps: 1_000_000,
        },
    )
    .expect("create encoder");
    let frame = solid_nv12(width as usize, height as usize, luma);
    for idx in 0..frames {
        let pts_us = (idx as i64 * 1_000_000) / i64::from(fps);
        enc.write_frame(pts_us, &frame).expect("write frame");
    }
    Box::new(enc).finalize().expect("finalize segment");
}

fn avg_luma(frame: &lumen_media::DecodedFrame) -> f64 {
    let (w, h, stride) = (
        frame.width as usize,
        frame.height as usize,
        frame.y_stride as usize,
    );
    let mut sum = 0_u64;
    for row in 0..h {
        let start = row * stride;
        sum += frame.y[start..start + w]
            .iter()
            .map(|&p| u64::from(p))
            .sum::<u64>();
    }
    sum as f64 / (w * h) as f64
}

fn assert_standard_mp4_boxes(bytes: &[u8]) {
    let boxes = mp4_top_level_boxes(bytes);
    let box_names: Vec<String> = boxes
        .iter()
        .map(|(k, off, sz)| format!("{}@{off}+{sz}", String::from_utf8_lossy(k)))
        .collect();
    assert_eq!(
        boxes.first().map(|(k, _, _)| k),
        Some(b"ftyp"),
        "expected leading ftyp box, got {box_names:?}"
    );
    assert!(
        boxes.iter().any(|(k, _, _)| k == b"moov"),
        "missing moov box in {box_names:?}"
    );
    assert!(
        boxes.iter().any(|(k, _, _)| k == b"mdat"),
        "missing mdat box in {box_names:?}"
    );
    assert!(
        !boxes.iter().any(|(k, _, _)| k == b"moof"),
        "expected non-fragmented MP4, got {box_names:?}"
    );
}

#[test]
fn concat_two_segments_preserves_duration_structure_and_pixel_content() {
    let dir = tempfile::tempdir().unwrap();
    let seg0 = dir.path().join("seg-000.mp4");
    let seg1 = dir.path().join("seg-001.mp4");
    let merged = dir.path().join("merged.mp4");

    encode_solid_segment(&seg0, 320, 240, 30, 30, 200);
    encode_solid_segment(&seg1, 320, 240, 30, 30, 50);

    let report = MfStreamCopyRemuxer
        .concat_stream_copy(&[seg0, seg1], &merged)
        .expect("stream-copy concat succeeds");
    assert_eq!(report.segments_merged, 2);
    assert_eq!(report.samples_copied, 60);
    assert!(
        (1_800_000..=2_200_000).contains(&report.duration_us),
        "duration_us = {}",
        report.duration_us
    );

    let bytes = std::fs::read(&merged).expect("merged mp4 exists");
    assert_standard_mp4_boxes(&bytes);

    let dur = mp4_duration_seconds(&bytes).expect("mvhd duration");
    assert!((1.8..=2.2).contains(&dur), "mvhd duration = {dur}s");

    let mut decoder = open_decoder(&merged).expect("decoder opens merged");
    let first = decoder
        .read_sequential()
        .expect("read frame 0")
        .expect("frame 0 exists");
    let y0 = avg_luma(&first);
    assert!((180.0..=220.0).contains(&y0), "seg0 avg luma = {y0}");

    let second_seg = decoder
        .seek_and_read(1_200_000)
        .expect("seek into second segment");
    let y1 = avg_luma(&second_seg);
    assert!((30.0..=70.0).contains(&y1), "seg1 avg luma = {y1}");
}

#[test]
fn single_segment_remux_writes_playable_non_fragmented_mp4() {
    let dir = tempfile::tempdir().unwrap();
    let seg0 = dir.path().join("seg-000.mp4");
    let merged = dir.path().join("single.mp4");

    encode_solid_segment(&seg0, 320, 240, 30, 30, 140);
    let report = MfStreamCopyRemuxer
        .concat_stream_copy(&[seg0], &merged)
        .expect("single remux succeeds");
    assert_eq!(report.segments_merged, 1);
    assert_eq!(report.samples_copied, 30);

    let bytes = std::fs::read(&merged).expect("single mp4 exists");
    assert_standard_mp4_boxes(&bytes);

    let mut decoder = open_decoder(&merged).expect("decoder opens");
    let frame = decoder
        .read_sequential()
        .expect("read")
        .expect("has frame 0");
    assert_eq!((frame.width, frame.height), (320, 240));
}
