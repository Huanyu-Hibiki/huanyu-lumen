use super::*;
use lumen_media::NullEncoder;

fn stub_factory() -> SegmentEncoderFactory {
    Box::new(|path, cfg| {
        std::fs::write(path, b"stub").map_err(|e| EncoderError::Io(e.to_string()))?;
        Ok((Box::new(NullEncoder::new(cfg)), "null-stub".to_string()))
    })
}

fn cfg(dir: &Path) -> SegmentWriterConfig {
    SegmentWriterConfig {
        segments_dir: dir.to_path_buf(),
        encoder: EncoderConfig {
            width: 4,
            height: 4,
            fps: 30,
            bitrate_bps: 100_000,
        },
        segment_duration_us: 1_000_000,
    }
}

#[test]
fn start_is_refused_while_unrecovered_segments_exist() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join(crate::finalize::SEGMENTS_SUBDIR)).unwrap();
    std::fs::write(
        root.join(crate::finalize::SEGMENTS_SUBDIR)
            .join("screen-seg-000000.active.mp4"),
        b"x",
    )
    .unwrap();
    let err =
        ensure_no_unrecovered_segments(root).expect_err("crash scene must not be overwritten");
    assert!(
        err.to_string().contains("screen-seg-000000.active.mp4"),
        "{err}"
    );
    let fresh = tempfile::tempdir().unwrap();
    assert!(ensure_no_unrecovered_segments(fresh.path()).is_ok());
}

#[test]
fn rolls_over_segments_and_commits_remainder_on_finish() {
    let dir = tempfile::tempdir().unwrap();
    let mut writer = SegmentedScreenWriter::new(cfg(dir.path()), stub_factory()).unwrap();
    let nv12 = vec![0_u8; 4 * 4 * 3 / 2];
    for _ in 0..75 {
        writer.write_frame(&nv12).unwrap();
    }
    assert_eq!(writer.committed_segments().len(), 2);
    let summary = writer.finish().unwrap();
    assert_eq!(summary.committed.len(), 3);
    assert_eq!(summary.total_frames, 75);
    assert_eq!(summary.backend_label.as_deref(), Some("null-stub"));
    assert_eq!(list_committed_segments(dir.path()).unwrap().len(), 3);
}

#[test]
fn abort_excludes_trailing_active_segment() {
    let dir = tempfile::tempdir().unwrap();
    let mut writer = SegmentedScreenWriter::new(cfg(dir.path()), stub_factory()).unwrap();
    let nv12 = vec![0_u8; 4 * 4 * 3 / 2];
    for _ in 0..75 {
        writer.write_frame(&nv12).unwrap();
    }
    let committed = writer.abort_unfinalized();
    assert_eq!(committed.len(), 2);
    let listed = list_committed_segments(dir.path()).unwrap();
    assert_eq!(listed.len(), 2);
    assert!(dir.path().join("screen-seg-000002.active.mp4").exists());
}

#[test]
fn commit_rename_failure_returns_error_without_marking_committed() {
    let dir = tempfile::tempdir().unwrap();
    // Pre-create a directory at the committed target path so rename fails cleanly.
    std::fs::create_dir_all(dir.path().join("screen-seg-000000.mp4")).unwrap();
    let mut writer = SegmentedScreenWriter::new(cfg(dir.path()), stub_factory()).unwrap();
    let nv12 = vec![0_u8; 4 * 4 * 3 / 2];
    writer.write_frame(&nv12).unwrap();
    let err = writer
        .finish()
        .err()
        .expect("rename over directory must fail");
    assert!(
        err.to_string().contains("rename finalized segment"),
        "{err}"
    );
    // Active file remains on disk (never silently deleted or falsely committed).
    assert!(dir.path().join("screen-seg-000000.active.mp4").exists());
}

#[cfg(windows)]
#[test]
fn transient_win_rename_predicate_matches_sharing_and_lock_violations() {
    assert!(is_transient_win_rename_error(
        &std::io::Error::from_raw_os_error(5)
    ));
    assert!(is_transient_win_rename_error(
        &std::io::Error::from_raw_os_error(32)
    ));
    assert!(is_transient_win_rename_error(
        &std::io::Error::from_raw_os_error(33)
    ));
    assert!(!is_transient_win_rename_error(
        &std::io::Error::from_raw_os_error(2)
    ));
}

#[test]
fn list_committed_segments_orders_numeric_past_999() {
    let dir = tempfile::tempdir().unwrap();
    for name in [
        "screen-seg-099.mp4",
        "screen-seg-100.mp4",
        "screen-seg-101.mp4",
        "screen-seg-999.mp4",
        "screen-seg-1000.mp4",
        "screen-seg-001001.mp4",
    ] {
        std::fs::write(dir.path().join(name), b"stub").unwrap();
    }
    let names: Vec<String> = list_committed_segments(dir.path())
        .unwrap()
        .into_iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        names,
        vec![
            "screen-seg-099.mp4",
            "screen-seg-100.mp4",
            "screen-seg-101.mp4",
            "screen-seg-999.mp4",
            "screen-seg-1000.mp4",
            "screen-seg-001001.mp4",
        ]
    );
}
