//! Thin cross-platform capture dispatch keeping `session.rs` and
//! `session_worker.rs` compact (`<= 400` lines) across Windows and macOS.

#![cfg(any(windows, target_os = "macos"))]

use std::sync::mpsc::SyncSender;
use std::time::Duration;

#[cfg(not(windows))]
use lumen_media::AudioCaptureReport;
use lumen_media::{CameraError, CameraSource, color::bgra_to_nv12};

use crate::CaptureError;
use crate::clock::{QpcClock, QpcOrigin};
use crate::session_config::CaptureTarget;

pub(crate) enum FramePixels {
    #[cfg_attr(windows, allow(dead_code))]
    Bgra(Vec<u8>),
    #[cfg(windows)]
    BgraPooled(Vec<u8>, SyncSender<Vec<u8>>),
    #[cfg_attr(windows, allow(dead_code))]
    Nv12(Vec<u8>),
}

pub(crate) struct CapturedFrame {
    pub(crate) pixels: FramePixels,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) t_us: i64,
}

impl CapturedFrame {
    pub(crate) fn into_nv12(self) -> Vec<u8> {
        match self.pixels {
            FramePixels::Nv12(nv12) => nv12,
            FramePixels::Bgra(bgra) => {
                bgra_to_nv12(&bgra, self.width as usize, self.height as usize)
            }
            #[cfg(windows)]
            FramePixels::BgraPooled(bgra, recycle) => {
                let nv12 = bgra_to_nv12(&bgra, self.width as usize, self.height as usize);
                let _ = recycle.try_send(bgra);
                nv12
            }
        }
    }
}

pub(crate) struct PlatformScreenCapture {
    #[cfg(windows)]
    inner: crate::wgc::WinWgcCapture,
    #[cfg(windows)]
    bridge_stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    #[cfg(windows)]
    bridge_dropped: std::sync::Arc<std::sync::atomic::AtomicU64>,
    #[cfg(windows)]
    bridge_join: Option<std::thread::JoinHandle<()>>,
    #[cfg(target_os = "macos")]
    inner: crate::mac_sck::MacSckCapture,
}

impl PlatformScreenCapture {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn start(
        fps: u32,
        excluded_pids: &[u32],
        enable_system_audio: bool,
        system_wav_path: std::path::PathBuf,
        flush_interval: Duration,
        target: &CaptureTarget,
        clock: QpcClock,
        origin: QpcOrigin,
        sink: SyncSender<CapturedFrame>,
    ) -> Result<Self, CaptureError> {
        #[cfg(windows)]
        {
            use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
            use std::sync::mpsc::TrySendError;

            let _ = (
                fps,
                excluded_pids,
                enable_system_audio,
                system_wav_path,
                flush_interval,
            );
            let (wgc_tx, wgc_rx) = std::sync::mpsc::sync_channel::<crate::wgc::WgcFrame>(64);
            let (recycle_tx, recycle_rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(4);
            let inner = crate::wgc::WinWgcCapture::start_for_target_with_recycle(
                target,
                clock,
                origin,
                wgc_tx,
                Some(recycle_rx),
            )?;
            let bridge_stop = std::sync::Arc::new(AtomicBool::new(false));
            let bridge_dropped = std::sync::Arc::new(AtomicU64::new(0));
            let stop_flag = std::sync::Arc::clone(&bridge_stop);
            let dropped_counter = std::sync::Arc::clone(&bridge_dropped);
            let bridge_join = std::thread::Builder::new()
                .name("lumen-wgc-bridge".into())
                .spawn(move || {
                    while let Ok(frame) = wgc_rx.recv() {
                        if stop_flag.load(Ordering::Acquire) {
                            break;
                        }
                        let out = CapturedFrame {
                            pixels: FramePixels::BgraPooled(frame.bgra, recycle_tx.clone()),
                            width: frame.width,
                            height: frame.height,
                            t_us: frame.t_us,
                        };
                        match sink.try_send(out) {
                            Ok(()) => {}
                            Err(TrySendError::Full(dropped)) => {
                                if let FramePixels::BgraPooled(bgra, tx) = dropped.pixels {
                                    let _ = tx.try_send(bgra);
                                }
                                dropped_counter.fetch_add(1, Ordering::Relaxed);
                            }
                            Err(TrySendError::Disconnected(_)) => break,
                        }
                    }
                })
                .map_err(|e| CaptureError::Os(format!("spawn wgc bridge: {e}")))?;
            Ok(Self {
                inner,
                bridge_stop,
                bridge_dropped,
                bridge_join: Some(bridge_join),
            })
        }
        #[cfg(target_os = "macos")]
        {
            let sys_cfg = enable_system_audio.then_some(crate::mac_sck::SystemAudioConfig {
                out_path: system_wav_path,
                flush_interval,
            });
            let inner = crate::mac_sck::MacSckCapture::start(
                fps,
                excluded_pids,
                sys_cfg,
                target,
                clock,
                origin,
                sink,
            )?;
            Ok(Self { inner })
        }
    }

    pub(crate) fn stop(&mut self) {
        #[cfg(windows)]
        {
            self.bridge_stop
                .store(true, std::sync::atomic::Ordering::Release);
            self.inner.stop();
            if let Some(j) = self.bridge_join.take() {
                let _ = j.join();
            }
        }
        #[cfg(target_os = "macos")]
        {
            self.inner.stop();
        }
    }

    #[cfg(not(windows))]
    pub(crate) fn take_system_audio_report(&mut self) -> Option<AudioCaptureReport> {
        self.inner.take_audio_report()
    }

    pub(crate) fn dropped_frames(&self) -> u64 {
        #[cfg(windows)]
        {
            self.inner.dropped_frames()
                + self
                    .bridge_dropped
                    .load(std::sync::atomic::Ordering::Relaxed)
        }
        #[cfg(not(windows))]
        {
            self.inner.dropped_frames()
        }
    }

    pub(crate) fn last_error(&self) -> Option<String> {
        self.inner.last_error()
    }
}

pub(crate) fn foreground_window_signature() -> Option<(isize, String)> {
    #[cfg(windows)]
    {
        let hwnd =
            unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow().0 as isize };
        (hwnd != 0).then(|| (hwnd, format!("hwnd:{hwnd:#x}")))
    }
    #[cfg(target_os = "macos")]
    {
        crate::mac_mouse::foreground_window_info()
    }
}

pub(crate) fn open_native_camera(
    override_src: Option<Box<dyn CameraSource>>,
) -> Result<Option<Box<dyn CameraSource>>, CaptureError> {
    match override_src {
        Some(src) => Ok(Some(src)),
        None => match lumen_media::open_camera(0) {
            Ok(c) => Ok(Some(c)),
            Err(CameraError::NoDevice) => Ok(None),
            Err(e) => Err(CaptureError::Camera(e)),
        },
    }
}
