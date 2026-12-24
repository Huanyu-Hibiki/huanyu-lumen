//! macOS `ScreenCaptureKit` screen + optional system audio capture wrapper
//! (M3-2 slice ④): direct NV12 (`'420v'`) video frames + 48 kHz stereo PCM
//! flushed crash-safely to `media/system.wav` on the shared monotonic clock.

#![cfg(target_os = "macos")]

use std::ffi::{CStr, c_char, c_void};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use lumen_media::AudioCaptureReport;

use crate::CaptureError;
use crate::clock::{QpcClock, QpcOrigin};
use crate::frame_guard;
pub(crate) use crate::mac_sck_audio::SystemAudioConfig;
use crate::mac_sck_audio::{SYSTEM_AUDIO_RATE, SystemAudioPacket, spawn_system_audio_writer};
use crate::mac_sck_sources::pack_target_ffi;
use crate::platform::{CapturedFrame, FramePixels};
use crate::session_config::CaptureTarget;

const ERR_CAP: usize = 512;

type VideoCb = extern "C" fn(
    ctx: *mut c_void,
    data: *const u8,
    len: usize,
    width: u32,
    height: u32,
    is_nv12: i32,
    ticks: u64,
);
type AudioCb = extern "C" fn(
    ctx: *mut c_void,
    pcm_stereo: *const i16,
    frame_count: usize,
    sample_rate: u32,
    ticks: u64,
);
type ErrCb = extern "C" fn(ctx: *mut c_void, utf8_err: *const c_char);

unsafe extern "C" {
    fn lumen_mac_sck_preflight() -> i32;
    fn lumen_mac_sck_start(
        fps: u32,
        excluded_pids: *const u32,
        excluded_pid_count: usize,
        capture_audio: i32,
        target_kind: i32,
        target_id: u32,
        rx: i32,
        ry: i32,
        rw: u32,
        rh: u32,
        video_cb: VideoCb,
        audio_cb: AudioCb,
        err_cb: ErrCb,
        ctx: *mut c_void,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> *mut c_void;
    fn lumen_mac_sck_stop(handle: *mut c_void);
}

/// Returns `true` if macOS Screen Recording permission is already granted.
pub fn screen_capture_preflight() -> bool {
    unsafe { lumen_mac_sck_preflight() != 0 }
}

struct SckSharedCtx {
    clock: QpcClock,
    origin: QpcOrigin,
    video_sink: SyncSender<CapturedFrame>,
    audio_sink: Option<SyncSender<SystemAudioPacket>>,
    dropped_frames: Arc<AtomicU64>,
    dropped_audio_packets: Arc<AtomicU64>,
    last_error: Arc<Mutex<Option<String>>>,
}

extern "C" fn on_video_frame(
    ctx: *mut c_void,
    data: *const u8,
    len: usize,
    width: u32,
    height: u32,
    is_nv12: i32,
    ticks: u64,
) {
    if ctx.is_null() || data.is_null() || len == 0 {
        return;
    }
    let shared = unsafe { &*(ctx as *const SckSharedCtx) };
    // Validate at the FFI boundary: a length that does not match the announced
    // geometry would otherwise hit `assert`s (abort in release) downstream.
    let Some(expected) = frame_guard::accepted_bytes(len, width, height, is_nv12 != 0) else {
        shared.dropped_frames.fetch_add(1, Ordering::Relaxed);
        frame_guard::report_rejection(&shared.last_error, len, width, height, is_nv12 != 0);
        return;
    };
    let slice = unsafe { std::slice::from_raw_parts(data, expected) };
    let pixels = if is_nv12 != 0 {
        FramePixels::Nv12(slice.to_vec())
    } else {
        FramePixels::Bgra(slice.to_vec())
    };
    let frame = CapturedFrame {
        pixels,
        width,
        height,
        t_us: shared.clock.ticks_since_us(&shared.origin, ticks).max(0),
    };
    if let Err(TrySendError::Full(_)) = shared.video_sink.try_send(frame) {
        shared.dropped_frames.fetch_add(1, Ordering::Relaxed);
    }
}

extern "C" fn on_audio_packet(
    ctx: *mut c_void,
    pcm_stereo: *const i16,
    frame_count: usize,
    sample_rate: u32,
    ticks: u64,
) {
    if ctx.is_null() || pcm_stereo.is_null() || frame_count == 0 || sample_rate == 0 {
        return;
    }
    // SAFETY: `ctx` is alive until after `lumen_mac_sck_stop`.
    let shared = unsafe { &*(ctx as *const SckSharedCtx) };
    let Some(sink) = shared.audio_sink.as_ref() else {
        return;
    };
    if sample_rate != SYSTEM_AUDIO_RATE {
        // SCK is configured for 48 kHz; surface rate mismatches once and drop.
        if let Ok(mut guard) = shared.last_error.lock()
            && guard
                .as_deref()
                .is_none_or(|m| !m.starts_with("system audio sample rate"))
        {
            *guard = Some(format!(
                "system audio sample rate {sample_rate} Hz != {SYSTEM_AUDIO_RATE} Hz; packets dropped"
            ));
        }
        return;
    }
    let Some(sample_count) = frame_count.checked_mul(2) else {
        return;
    };
    let samples = unsafe { std::slice::from_raw_parts(pcm_stereo, sample_count) };
    let t_us = shared.clock.ticks_since_us(&shared.origin, ticks).max(0);
    if let Err(TrySendError::Full(_)) = sink.try_send((t_us, samples.to_vec())) {
        let drops = shared.dropped_audio_packets.fetch_add(1, Ordering::Relaxed) + 1;
        if drops == 1
            && let Ok(mut guard) = shared.last_error.lock()
            && guard.is_none()
        {
            *guard = Some("system audio queue overflow; packets dropped".into());
        }
    }
}

extern "C" fn on_stream_error(ctx: *mut c_void, utf8_err: *const c_char) {
    if ctx.is_null() || utf8_err.is_null() {
        return;
    }
    // SAFETY: `ctx` is alive until after `lumen_mac_sck_stop`.
    let shared = unsafe { &*(ctx as *const SckSharedCtx) };
    let msg = unsafe { CStr::from_ptr(utf8_err) }
        .to_string_lossy()
        .into_owned();
    if let Ok(mut guard) = shared.last_error.lock() {
        *guard = Some(msg);
    }
}

/// Active `ScreenCaptureKit` capture stream for display, window, or region
/// video plus optional system audio loopback.
pub(crate) struct MacSckCapture {
    handle: *mut c_void,
    ctx_ptr: *mut SckSharedCtx,
    dropped_frames: Arc<AtomicU64>,
    last_error: Arc<Mutex<Option<String>>>,
    audio_join: Option<JoinHandle<Result<AudioCaptureReport, CaptureError>>>,
    audio_report: Option<AudioCaptureReport>,
    stopped: AtomicBool,
}

// SAFETY: stream stop/drop executes strictly synchronized through GCD queues
// in `lumen_mac_sck_stop`, and all Rust fields are `Send`.
unsafe impl Send for MacSckCapture {}

impl MacSckCapture {
    pub(crate) fn start(
        fps: u32,
        excluded_pids: &[u32],
        system_audio: Option<SystemAudioConfig>,
        target: &CaptureTarget,
        clock: QpcClock,
        origin: QpcOrigin,
        video_sink: SyncSender<CapturedFrame>,
    ) -> Result<Self, CaptureError> {
        let capture_audio = i32::from(system_audio.is_some());
        let (target_kind, target_id, rx, ry, rw, rh) = pack_target_ffi(target);
        let (audio_sink, audio_join) = match system_audio {
            Some(cfg) => {
                let (tx, j) = spawn_system_audio_writer(cfg)?;
                (Some(tx), Some(j))
            }
            None => (None, None),
        };
        let dropped_frames = Arc::new(AtomicU64::new(0));
        let dropped_audio_packets = Arc::new(AtomicU64::new(0));
        let last_error = Arc::new(Mutex::new(None));
        let ctx_box = Box::new(SckSharedCtx {
            clock,
            origin,
            video_sink,
            audio_sink,
            dropped_frames: Arc::clone(&dropped_frames),
            dropped_audio_packets,
            last_error: Arc::clone(&last_error),
        });
        let ctx_ptr = Box::into_raw(ctx_box);
        let mut err = [0 as c_char; ERR_CAP];
        let handle = unsafe {
            lumen_mac_sck_start(
                fps.max(1),
                excluded_pids.as_ptr(),
                excluded_pids.len(),
                capture_audio,
                target_kind,
                target_id,
                rx,
                ry,
                rw,
                rh,
                on_video_frame,
                on_audio_packet,
                on_stream_error,
                ctx_ptr.cast::<c_void>(),
                err.as_mut_ptr(),
                err.len(),
            )
        };
        if handle.is_null() {
            // SAFETY: `lumen_mac_sck_start` failed before retaining callbacks.
            unsafe { drop(Box::from_raw(ctx_ptr)) };
            if let Some(j) = audio_join {
                let _ = j.join();
            }
            let msg = unsafe { CStr::from_ptr(err.as_ptr()) }
                .to_string_lossy()
                .into_owned();
            return Err(CaptureError::Os(format!("ScreenCaptureKit start: {msg}")));
        }
        Ok(Self {
            handle,
            ctx_ptr,
            dropped_frames,
            last_error,
            audio_join,
            audio_report: None,
            stopped: AtomicBool::new(false),
        })
    }

    pub(crate) fn stop(&mut self) {
        if self.stopped.swap(true, Ordering::AcqRel) {
            return;
        }
        if !self.handle.is_null() {
            unsafe { lumen_mac_sck_stop(self.handle) };
            self.handle = std::ptr::null_mut();
        }
        if !self.ctx_ptr.is_null() {
            // SAFETY: `lumen_mac_sck_stop` drained both serial queues, so no
            // callback holds a reference to `ctx_ptr`.
            let ctx = unsafe { Box::from_raw(self.ctx_ptr) };
            self.ctx_ptr = std::ptr::null_mut();
            drop(ctx);
        }
        if let Some(j) = self.audio_join.take() {
            match j.join() {
                Ok(Ok(report)) => self.audio_report = Some(report),
                Ok(Err(e)) => eprintln!("[lumen-capture] sck audio finalize failed: {e}"),
                Err(_) => eprintln!("[lumen-capture] sck audio thread panicked"),
            }
        }
    }

    pub(crate) fn take_audio_report(&mut self) -> Option<AudioCaptureReport> {
        self.audio_report.take()
    }

    pub(crate) fn dropped_frames(&self) -> u64 {
        self.dropped_frames.load(Ordering::Relaxed)
    }

    pub(crate) fn last_error(&self) -> Option<String> {
        self.last_error.lock().ok().and_then(|g| g.clone())
    }
}

impl Drop for MacSckCapture {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::CapturedFrame;

    fn ctx_with_sink() -> (
        Box<SckSharedCtx>,
        std::sync::mpsc::Receiver<(i64, Vec<i16>)>,
    ) {
        let clock = QpcClock::new();
        let origin = clock.recording_origin();
        let (video_tx, _video_rx) = std::sync::mpsc::sync_channel::<CapturedFrame>(1);
        let (audio_tx, audio_rx) = std::sync::mpsc::sync_channel::<(i64, Vec<i16>)>(8);
        let ctx = Box::new(SckSharedCtx {
            clock,
            origin,
            video_sink: video_tx,
            audio_sink: Some(audio_tx),
            dropped_frames: Arc::new(AtomicU64::new(0)),
            dropped_audio_packets: Arc::new(AtomicU64::new(0)),
            last_error: Arc::new(Mutex::new(None)),
        });
        (ctx, audio_rx)
    }

    #[test]
    fn non_48k_system_audio_is_dropped_and_reported_once() {
        let (ctx, audio_rx) = ctx_with_sink();
        let ctx_ptr = Box::into_raw(ctx);
        let pcm = [0_i16; 480];
        on_audio_packet(ctx_ptr.cast::<c_void>(), pcm.as_ptr(), 240, 44_100, 0);
        on_audio_packet(ctx_ptr.cast::<c_void>(), pcm.as_ptr(), 240, 44_100, 1_000);
        assert!(audio_rx.try_recv().is_err());
        let ctx = unsafe { Box::from_raw(ctx_ptr) };
        let err = ctx.last_error.lock().unwrap().clone();
        assert!(
            err.as_deref()
                .is_some_and(|m| m.contains("44100 Hz") && m.contains("48000 Hz")),
            "got {err:?}"
        );
    }

    #[test]
    fn rate_48k_packets_pass_through_to_the_writer() {
        let (ctx, audio_rx) = ctx_with_sink();
        let ctx_ptr = Box::into_raw(ctx);
        let pcm = [7_i16; 96];
        on_audio_packet(
            ctx_ptr.cast::<c_void>(),
            pcm.as_ptr(),
            48,
            SYSTEM_AUDIO_RATE,
            0,
        );
        let (t_us, got) = audio_rx.try_recv().expect("48 kHz packet forwarded");
        assert_eq!((t_us, got.len(), got[0]), (0, 96, 7));
        let ctx = unsafe { Box::from_raw(ctx_ptr) };
        assert!(ctx.last_error.lock().unwrap().is_none());
    }
}

#[cfg(test)]
#[path = "mac_sck_tests.rs"]
mod frame_tests;
