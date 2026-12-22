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
use windows::Graphics::DirectX::Direct3D11::{IDirect3DDevice, IDirect3DSurface};
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::{HMODULE, RPC_E_CHANGED_MODE};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
use windows::Win32::System::Com::{CO_MTA_USAGE_COOKIE, CoDecrementMTAUsage, CoIncrementMTAUsage};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};
use windows::core::{IInspectable, Interface, Ref};

use crate::CaptureError;
use crate::clock::{QpcClock, QpcOrigin};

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
                    clock,
                    origin,
                    sink,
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

struct MtaUsage {
    cookie: CO_MTA_USAGE_COOKIE,
    ro_initialized: bool,
}
// SAFETY: opaque handle scoped strictly to the capture worker thread.
unsafe impl Send for MtaUsage {}
impl Drop for MtaUsage {
    fn drop(&mut self) {
        unsafe {
            if self.ro_initialized {
                RoUninitialize();
            }
            let _ = CoDecrementMTAUsage(self.cookie);
        }
    }
}

/// D3D11 immediate-context work serialized via Mutex (free-threaded device).
struct GpuState {
    context: ID3D11DeviceContext,
    staging: Option<(ID3D11Texture2D, u32, u32)>,
}
// SAFETY: all accesses are serialized by the Mutex in `ProcessingState`.
unsafe impl Send for GpuState {}

struct ProcessingState {
    gpu: Mutex<GpuState>,
    sink: SyncSender<WgcFrame>,
    dropped_frames: Arc<AtomicU64>,
    last_error: Arc<Mutex<Option<String>>>,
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

fn staging_desc_from(mut desc: D3D11_TEXTURE2D_DESC) -> D3D11_TEXTURE2D_DESC {
    desc.Usage = D3D11_USAGE_STAGING;
    desc.BindFlags = 0;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
    desc.MiscFlags = 0;
    desc.MipLevels = 1;
    desc.ArraySize = 1;
    desc.SampleDesc.Count = 1;
    desc.SampleDesc.Quality = 0;
    desc
}

fn capture_session(
    clock: QpcClock,
    origin: QpcOrigin,
    sink: SyncSender<WgcFrame>,
    stop: &AtomicBool,
    dropped_frames: Arc<AtomicU64>,
    last_error: Arc<Mutex<Option<String>>>,
    ready_tx: &mut Option<SyncSender<Result<(), CaptureError>>>,
) -> Result<(), CaptureError> {
    // WinRT/WGC delivery requires an initialized MTA apartment on this thread.
    // SAFETY: RoInitialize on this thread; RPC_E_CHANGED_MODE is fine when
    // the thread is already MTA.
    let hr = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    let ro_initialized = match hr {
        Ok(()) => true,
        Err(e) if e.code() == RPC_E_CHANGED_MODE => false,
        Err(e) => return Err(CaptureError::Os(format!("RoInitialize failed: {e}"))),
    };
    let cookie = unsafe { CoIncrementMTAUsage() }.map_err(os_err("CoIncrementMTAUsage"))?;
    let _keep_mta_alive = MtaUsage {
        cookie,
        ro_initialized,
    };

    unsafe {
        let mut device: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
        .map_err(os_err("D3D11CreateDevice"))?;
        let device = device.expect("D3D11CreateDevice returns a device");
        let context = context.expect("D3D11CreateDevice returns a context");
        if let Ok(mt) = device.cast::<ID3D11Multithread>() {
            let _ = mt.SetMultithreadProtected(true);
        }

        let dxgi_device: IDXGIDevice = device.cast().map_err(os_err("cast IDXGIDevice"))?;
        let inspectable = CreateDirect3D11DeviceFromDXGIDevice(&dxgi_device)
            .map_err(os_err("CreateDirect3D11DeviceFromDXGIDevice"))?;
        let winrt_device: IDirect3DDevice =
            inspectable.cast().map_err(os_err("cast IDirect3DDevice"))?;

        let monitor = MonitorFromPoint(Default::default(), MONITOR_DEFAULTTOPRIMARY);
        let interop: IGraphicsCaptureItemInterop =
            windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
                .map_err(os_err("capture interop factory"))?;
        if !GraphicsCaptureSession::IsSupported().map_err(os_err("IsSupported"))? {
            return Err(CaptureError::Os(
                "WGC is not supported on this system".into(),
            ));
        }
        let item: GraphicsCaptureItem = interop
            .CreateForMonitor(monitor)
            .map_err(os_err("CreateForMonitor"))?;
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

        let handler_state = Arc::new(ProcessingState {
            gpu: Mutex::new(GpuState {
                context,
                staging: None,
            }),
            sink,
            dropped_frames,
            last_error,
            clock,
            origin,
        });
        let handler: TypedEventHandler<Direct3D11CaptureFramePool, IInspectable> =
            TypedEventHandler::new(
                move |pool: Ref<Direct3D11CaptureFramePool>, _args: Ref<IInspectable>| {
                    drain_frames(pool.unwrap(), &handler_state);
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
        while !stop.load(Ordering::Acquire) {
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
        let readback = frame
            .Surface()
            .map_err(|e| CaptureError::Os(format!("frame.Surface: {e}")))
            .and_then(|surface| {
                let res = readback_bgra(&mut gpu, &surface);
                drop(surface);
                res
            });
        let _ = frame.Close();
        match readback {
            Ok((bgra, width, height)) => {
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
                eprintln!("[lumen-capture] frame readback failed: {e}");
            }
        }
    }
}

/// Copies the capture surface into a CPU staging texture and returns the
/// tightly packed BGRA bytes (honouring the device row pitch).
fn readback_bgra(
    gpu: &mut GpuState,
    surface: &IDirect3DSurface,
) -> Result<(Vec<u8>, u32, u32), CaptureError> {
    unsafe {
        let access: IDirect3DDxgiInterfaceAccess = surface
            .cast()
            .map_err(os_err("surface.cast(dxgi access)"))?;
        let texture: ID3D11Texture2D = access
            .GetInterface()
            .map_err(os_err("GetInterface(ID3D11Texture2D)"))?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        texture.GetDesc(&mut desc);
        let (w, h) = (desc.Width, desc.Height);

        let reuse = gpu
            .staging
            .as_ref()
            .is_some_and(|(_, sw, sh)| *sw == w && *sh == h);
        let staging_texture = if reuse {
            gpu.staging.as_ref().expect("checked").0.clone()
        } else {
            let desc = staging_desc_from(desc);
            let mut new_texture: Option<ID3D11Texture2D> = None;
            gpu.context
                .GetDevice()?
                .CreateTexture2D(&desc, None, Some(&mut new_texture))
                .map_err(os_err("CreateTexture2D"))?;
            let t = new_texture.expect("texture created");
            gpu.staging = Some((t.clone(), w, h));
            t
        };

        gpu.context.CopyResource(&staging_texture, &texture);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        gpu.context
            .Map(&staging_texture, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .map_err(os_err("Map staging"))?;
        let row_bytes = (w as usize) * 4;
        if mapped.pData.is_null() || (mapped.RowPitch as usize) < row_bytes {
            gpu.context.Unmap(&staging_texture, 0);
            return Err(CaptureError::Os(format!(
                "Map staging returned invalid layout: null={}, row_pitch={}, row_bytes={row_bytes}",
                mapped.pData.is_null(),
                mapped.RowPitch
            )));
        }
        let mut out = Vec::with_capacity(row_bytes * h as usize);
        let src = std::slice::from_raw_parts(
            mapped.pData as *const u8,
            mapped.RowPitch as usize * h as usize,
        );
        for row in 0..h as usize {
            let start = row * mapped.RowPitch as usize;
            out.extend_from_slice(&src[start..start + row_bytes]);
        }
        gpu.context.Unmap(&staging_texture, 0);
        Ok((out, w, h))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staging_desc_uses_cpu_access_read_flag() {
        let src = D3D11_TEXTURE2D_DESC {
            Width: 2560,
            Height: 1440,
            MipLevels: 4,
            ArraySize: 2,
            BindFlags: 0x28,
            MiscFlags: 0x800,
            SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC {
                Count: 4,
                Quality: 2,
            },
            ..Default::default()
        };
        let dst = staging_desc_from(src);
        assert_eq!(dst.Usage, D3D11_USAGE_STAGING);
        assert_eq!(dst.CPUAccessFlags, D3D11_CPU_ACCESS_READ.0 as u32);
        assert_ne!(dst.CPUAccessFlags, D3D11_MAP_READ.0 as u32);
        assert_eq!(dst.BindFlags, 0);
        assert_eq!(dst.MiscFlags, 0);
        assert_eq!(dst.MipLevels, 1);
        assert_eq!(dst.ArraySize, 1);
        assert_eq!(dst.SampleDesc.Count, 1);
        assert_eq!(dst.SampleDesc.Quality, 0);
    }
}
