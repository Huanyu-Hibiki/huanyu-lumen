//! `WinWgcCapture` (M3-1 slice 3): Windows Graphics Capture of the primary monitor
//! with cursor hidden, delivering tightly packed BGRA8 frames on the recording clock.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::core::{IInspectable, Ref};

use crate::CaptureError;
use crate::clock::{QpcClock, QpcOrigin};
use crate::frame_guard::{accepted_bytes, report_rejection};
use crate::session_config::CaptureTarget;
use crate::wgc_readback::{
    ContentSizeAction, GpuState, classify_content_size, init_wgc_d3d11, readback_bgra,
};
use crate::win_sources::{CropRect, ResolvedWgcTarget, resolve_wgc_target};

fn os_err(ctx: &'static str) -> impl Fn(windows::core::Error) -> CaptureError {
    move |e| CaptureError::Os(format!("{ctx}: {e}"))
}

/// One captured monitor frame, tightly packed BGRA8 on the CPU.
#[derive(Debug, Clone)]
pub struct WgcFrame {
    pub bgra: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub t_us: i64,
}

/// Installed monitor capture. Drop (or `stop`) closes the session and joins
/// the worker.
pub struct WinWgcCapture {
    stop: Arc<AtomicBool>,
    dropped_frames: Arc<AtomicU64>,
    last_error: Arc<Mutex<Option<String>>>,
    join: Option<JoinHandle<()>>,
}

impl WinWgcCapture {
    /// Starts capturing the primary monitor; frames are delivered at the
    /// monitor's refresh cadence with recording-clock timestamps.
    pub fn start(
        clock: QpcClock,
        origin: QpcOrigin,
        sink: SyncSender<WgcFrame>,
    ) -> Result<WinWgcCapture, CaptureError> {
        Self::start_for_target(&CaptureTarget::PrimaryDisplay, clock, origin, sink)
    }

    /// Starts capturing the specified [`CaptureTarget`] (primary display,
    /// secondary display, specific window, or cropped monitor region).
    pub fn start_for_target(
        target: &CaptureTarget,
        clock: QpcClock,
        origin: QpcOrigin,
        sink: SyncSender<WgcFrame>,
    ) -> Result<WinWgcCapture, CaptureError> {
        Self::start_for_target_with_recycle(target, clock, origin, sink, None)
    }

    pub(crate) fn start_for_target_with_recycle(
        target: &CaptureTarget,
        clock: QpcClock,
        origin: QpcOrigin,
        sink: SyncSender<WgcFrame>,
        recycle_rx: Option<mpsc::Receiver<Vec<u8>>>,
    ) -> Result<WinWgcCapture, CaptureError> {
        let target = target.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let dropped_frames = Arc::new(AtomicU64::new(0));
        let last_error = Arc::new(Mutex::new(None));
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), CaptureError>>(1);
        let thread_stop = Arc::clone(&stop);
        let thread_dropped = Arc::clone(&dropped_frames);
        let thread_error = Arc::clone(&last_error);
        let join = std::thread::Builder::new()
            .name("lumen-wgc-capture".into())
            .spawn(move || {
                let mut ready_tx = Some(ready_tx);
                if let Err(e) = capture_session(
                    target,
                    clock,
                    origin,
                    sink,
                    recycle_rx,
                    &thread_stop,
                    thread_dropped,
                    Arc::clone(&thread_error),
                    &mut ready_tx,
                ) {
                    if let Some(tx) = ready_tx.take() {
                        let _ = tx.send(Err(e));
                    } else {
                        record_error(&thread_error, e.to_string());
                        eprintln!("[lumen-capture] wgc capture failed: {e}");
                    }
                }
            })
            .map_err(|e| CaptureError::Os(format!("spawn wgc worker: {e}")))?;
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(WinWgcCapture {
                stop,
                dropped_frames,
                last_error,
                join: Some(join),
            }),
            Ok(Err(e)) => {
                let _ = join.join();
                Err(e)
            }
            Err(_) => {
                let _ = join.join();
                Err(CaptureError::Os("wgc worker died before ready".into()))
            }
        }
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }

    pub fn dropped_frames(&self) -> u64 {
        self.dropped_frames.load(Ordering::Relaxed)
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error.lock().ok().and_then(|g| g.clone())
    }
}

impl Drop for WinWgcCapture {
    fn drop(&mut self) {
        self.stop();
    }
}

struct ProcessingState {
    gpu: Mutex<GpuState>,
    sink: SyncSender<WgcFrame>,
    dropped_frames: Arc<AtomicU64>,
    last_error: Arc<Mutex<Option<String>>>,
    fatal: Arc<AtomicBool>,
    crop: Option<CropRect>,
    clock: QpcClock,
    origin: QpcOrigin,
}

fn record_error(slot: &Mutex<Option<String>>, msg: String) {
    if let Ok(mut guard) = slot.lock()
        && guard.is_none()
    {
        *guard = Some(msg);
    }
}

#[allow(clippy::too_many_arguments)]
fn capture_session(
    target: CaptureTarget,
    clock: QpcClock,
    origin: QpcOrigin,
    sink: SyncSender<WgcFrame>,
    recycle_rx: Option<mpsc::Receiver<Vec<u8>>>,
    stop: &AtomicBool,
    dropped_frames: Arc<AtomicU64>,
    last_error: Arc<Mutex<Option<String>>>,
    ready_tx: &mut Option<SyncSender<Result<(), CaptureError>>>,
) -> Result<(), CaptureError> {
    let (_keep_mta_alive, context, winrt_device) = init_wgc_d3d11()?;

    unsafe {
        let resolved = resolve_wgc_target(&target)?;
        let interop: IGraphicsCaptureItemInterop =
            windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
                .map_err(os_err("capture interop factory"))?;
        if !GraphicsCaptureSession::IsSupported().map_err(os_err("IsSupported"))? {
            return Err(CaptureError::Os(
                "WGC is not supported on this system".into(),
            ));
        }
        let (item, crop): (GraphicsCaptureItem, Option<CropRect>) = match resolved {
            ResolvedWgcTarget::Monitor { hmonitor, crop } => (
                interop
                    .CreateForMonitor(hmonitor)
                    .map_err(os_err("CreateForMonitor"))?,
                crop,
            ),
            ResolvedWgcTarget::Window { hwnd } => (
                interop
                    .CreateForWindow(hwnd)
                    .map_err(os_err("CreateForWindow"))?,
                None,
            ),
        };
        let size = item.Size().map_err(os_err("capture item Size"))?;

        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &winrt_device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            3,
            size,
        )
        .map_err(os_err("CreateFreeThreaded"))?;
        let session = pool
            .CreateCaptureSession(&item)
            .map_err(os_err("CreateCaptureSession"))?;
        session
            .SetIsCursorCaptureEnabled(false)
            .map_err(os_err("SetIsCursorCaptureEnabled"))?;
        // Best-effort borderless capture; verified on AMD Radeon 780M (32.0.32031.5009).
        let _ = session.SetIsBorderRequired(false);

        let fatal = Arc::new(AtomicBool::new(false));
        let handler_state = Arc::new(ProcessingState {
            gpu: Mutex::new(GpuState {
                winrt_device,
                pool_size: (size.Width.max(1) as u32, size.Height.max(1) as u32),
                context,
                staging: None,
                recycle_rx,
            }),
            sink,
            dropped_frames,
            last_error,
            fatal: Arc::clone(&fatal),
            crop,
            clock,
            origin,
        });
        let handler: TypedEventHandler<Direct3D11CaptureFramePool, IInspectable> =
            TypedEventHandler::new(
                move |pool: Ref<Direct3D11CaptureFramePool>, _args: Ref<IInspectable>| {
                    if let Some(pool) = pool.as_ref() {
                        drain_frames(pool, &handler_state);
                    }
                    Ok(())
                },
            );
        let token = pool
            .FrameArrived(&handler)
            .map_err(os_err("FrameArrived"))?;
        session.StartCapture().map_err(os_err("StartCapture"))?;
        if let Some(tx) = ready_tx.take() {
            let _ = tx.send(Ok(()));
        }
        eprintln!(
            "[lumen-capture] wgc session started: {}x{}",
            size.Width, size.Height
        );
        while !stop.load(Ordering::Acquire) && !fatal.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = pool.RemoveFrameArrived(token);
        let _ = session.Close();
        let _ = pool.Close();
        Ok(())
    }
}

fn drain_frames(pool: &Direct3D11CaptureFramePool, state: &Arc<ProcessingState>) {
    let Ok(mut gpu) = state.gpu.lock() else {
        return;
    };
    loop {
        let Ok(frame) = pool.TryGetNextFrame() else {
            break;
        };
        let t_us = state.clock.since_us(&state.origin);
        let raw_cs = frame.ContentSize().ok().map(|s| (s.Width, s.Height));
        let content_size = match classify_content_size(raw_cs, gpu.pool_size.0, gpu.pool_size.1) {
            Some(ContentSizeAction::SkipDegenerate) => {
                let _ = frame.Close();
                state.dropped_frames.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            Some(ContentSizeAction::RecreatePool(nw, nh)) => {
                let _ = frame.Close();
                let new_size = SizeInt32 {
                    Width: nw as i32,
                    Height: nh as i32,
                };
                match pool.Recreate(
                    &gpu.winrt_device,
                    DirectXPixelFormat::B8G8R8A8UIntNormalized,
                    3,
                    new_size,
                ) {
                    Ok(()) => {
                        gpu.pool_size = (nw, nh);
                        continue;
                    }
                    Err(e) => {
                        record_error(
                            &state.last_error,
                            format!("Recreate({nw}x{nh}) failed: {e}"),
                        );
                        state.dropped_frames.fetch_add(1, Ordering::Relaxed);
                        state.fatal.store(true, Ordering::Release);
                        break;
                    }
                }
            }
            Some(ContentSizeAction::Readback(cw, ch)) => Some((cw, ch)),
            None => None,
        };
        let readback = frame
            .Surface()
            .map_err(|e| CaptureError::Os(format!("frame.Surface: {e}")))
            .and_then(|surface| {
                let res = readback_bgra(&mut gpu, &surface, content_size, state.crop);
                drop(surface);
                res
            });
        let _ = frame.Close();
        match readback {
            Ok((mut bgra, width, height)) => {
                let Some(expected) = accepted_bytes(bgra.len(), width, height, false) else {
                    report_rejection(&state.last_error, bgra.len(), width, height, false);
                    state.dropped_frames.fetch_add(1, Ordering::Relaxed);
                    continue;
                };
                bgra.truncate(expected);
                match state.sink.try_send(WgcFrame {
                    bgra,
                    width,
                    height,
                    t_us,
                }) {
                    Ok(()) => {}
                    Err(TrySendError::Full(_)) => {
                        state.dropped_frames.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(TrySendError::Disconnected(_)) => break,
                }
            }
            Err(e) => {
                record_error(&state.last_error, e.to_string());
                state.dropped_frames.fetch_add(1, Ordering::Relaxed);
                eprintln!("[lumen-capture] frame readback failed: {e}");
            }
        }
    }
}
