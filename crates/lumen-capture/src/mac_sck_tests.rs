//! FFI-boundary frame validation (2026-12-24 review): truncated or degenerate
//! frames are dropped and reported, never forwarded to downstream `assert`s.

use super::*;

#[test]
fn truncated_or_degenerate_frames_are_dropped_not_forwarded() {
    let clock = QpcClock::new();
    let origin = clock.recording_origin();
    let (video_tx, video_rx) = std::sync::mpsc::sync_channel::<CapturedFrame>(4);
    let ctx = Box::new(SckSharedCtx {
        clock,
        origin,
        video_sink: video_tx,
        audio_sink: None,
        dropped_frames: Arc::new(AtomicU64::new(0)),
        dropped_audio_packets: Arc::new(AtomicU64::new(0)),
        last_error: Arc::new(Mutex::new(None)),
    });
    let ctx_ptr = Box::into_raw(ctx);
    let short = [0_u8; 7];
    // 4×4 NV12 needs 24 bytes; 3×4 is not a valid capture geometry.
    on_video_frame(
        ctx_ptr.cast::<c_void>(),
        short.as_ptr(),
        short.len(),
        4,
        4,
        1,
        0,
    );
    on_video_frame(
        ctx_ptr.cast::<c_void>(),
        short.as_ptr(),
        short.len(),
        3,
        4,
        1,
        1,
    );
    assert!(video_rx.try_recv().is_err(), "nothing may be forwarded");
    let ctx = unsafe { Box::from_raw(ctx_ptr) };
    assert_eq!(ctx.dropped_frames.load(Ordering::Relaxed), 2);
    assert!(ctx.last_error.lock().unwrap().is_some());
}
