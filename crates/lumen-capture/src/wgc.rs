//! `WinWgcCapture` (M3-1 slice 3): Windows Graphics Capture of the primary
//! monitor with the cursor hidden, delivering CPU-side BGRA frames on the
//! recording clock.
//!
//! Architecture §8 mechanics:
//! - `IsCursorCaptureEnabled(false)` — the cursor is composited later (§6.2
//!   pass 3), never baked into the source video;
//! - `IsBorderRequired(false)` — best effort (older builds keep the border;
//!   the frame content is unaffected);
//! - frames are processed inside the `FrameArrived` handler (the
//!   battle-tested WGC path): drain + GPU→CPU staging readback there, handed
//!   to the recorder over the channel.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DSurface;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Device,
    ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::core::Interface;

use crate::CaptureError;
use crate::clock::{QpcClock, QpcOrigin};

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
    join: Option<JoinHandle<()>>,
}

impl WinWgcCapture {
    /// Starts capturing the primary monitor; frames are delivered at the
    /// monitor's refresh cadence with recording-clock timestamps.
    pub fn start(
        clock: QpcClock,
        origin: QpcOrigin,
        sink: Sender<WgcFrame>,
    ) -> Result<WinWgcCapture, CaptureError> {
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let join = std::thread::Builder::new()
            .name("lumen-wgc-capture".into())
            .spawn(move || {
                if let Err(e) = capture_session(clock, origin, sink, &thread_stop) {
                    eprintln!("[lumen-capture] wgc capture failed: {e}");
                }
            })
            .map_err(|e| CaptureError::Os(format!("spawn wgc worker: {e}")))?;
        Ok(WinWgcCapture {
            stop,
            join: Some(join),
        })
    }

    pub fn stop(mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for WinWgcCapture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

/// Keeps the MTA alive for the capture thread's lifetime.
struct MtaUsage {
    cookie: windows::Win32::System::Com::CO_MTA_USAGE_COOKIE,
    /// Whether `RoInitialize` succeeded on this thread (then it must be
    /// uninitialized on drop).
    ro_initialized: bool,
}
// SAFETY: the cookie is an opaque handle; it only lives on this thread.
unsafe impl Send for MtaUsage {}
impl Drop for MtaUsage {
    fn drop(&mut self) {
        // SAFETY: paired with the init calls above.
        unsafe {
            if self.ro_initialized {
                windows::Win32::System::WinRT::RoUninitialize();
            }
            let _ = windows::Win32::System::Com::CoDecrementMTAUsage(self.cookie);
        }
    }
}

/// D3D11 immediate-context work is serialized through this mutex; the Win32
/// COM types themselves are not `Send`, so the bundle asserts it explicitly
/// (the D3D11 runtime guarantees immediate-context thread safety without the
/// `D3D11_CREATE_DEVICE_SINGLETHREADED` flag).
struct GpuState {
    context: ID3D11DeviceContext,
    staging: Option<(ID3D11Texture2D, u32, u32)>,
}

// SAFETY: every access goes through the `Mutex` below; the D3D11 immediate
// context is free-threaded for CopyResource/Map/Unmap on this flagless device.
unsafe impl Send for GpuState {}

struct ProcessingState {
    gpu: Mutex<GpuState>,
    sink: Sender<WgcFrame>,
    clock: QpcClock,
    origin: QpcOrigin,
}

fn capture_session(
    clock: QpcClock,
    origin: QpcOrigin,
    sink: Sender<WgcFrame>,
    stop: &AtomicBool,
) -> Result<(), CaptureError> {
    // WinRT/WGC delivery requires an initialized apartment on this thread: a
    // bare thread makes the session *start* silently but no frame ever
    // arrives (TryGetNextFrame returns null even inside FrameArrived). This
    // mirrors the windows-capture crate: RoInitialize (MTA) +
    // CoIncrementMTAUsage for the thread lifetime.
    // SAFETY: RoInitialize on this thread; RPC_E_CHANGED_MODE is fine when
    // the thread is already MTA.
    let hr = unsafe {
        windows::Win32::System::WinRT::RoInitialize(
            windows::Win32::System::WinRT::RO_INIT_MULTITHREADED,
        )
    };
    let ro_initialized = match hr {
        Ok(()) => true,
        Err(e) if e.code() == windows::Win32::Foundation::RPC_E_CHANGED_MODE => false,
        Err(e) => return Err(CaptureError::Os(format!("RoInitialize failed: {e}"))),
    };
    // SAFETY: CoIncrementMTAUsage is a plain syscall.
    let cookie = unsafe { windows::Win32::System::Com::CoIncrementMTAUsage() }
        .map_err(|e| CaptureError::Os(format!("CoIncrementMTAUsage: {e}")))?;
    let _keep_mta_alive = MtaUsage {
        cookie,
        ro_initialized,
    };

    // SAFETY: D3D11 device creation with BGRA support (WGC requires it).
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
        .map_err(|e| CaptureError::Os(format!("D3D11CreateDevice: {e}")))?;
        let device = device.expect("D3D11CreateDevice returns a device");
        let context = context.expect("D3D11CreateDevice returns a context");

        let dxgi_device: IDXGIDevice = device
            .cast()
            .map_err(|e| CaptureError::Os(format!("device.cast::<IDXGIDevice>: {e}")))?;
        let inspectable = CreateDirect3D11DeviceFromDXGIDevice(&dxgi_device)
            .map_err(|e| CaptureError::Os(format!("CreateDirect3D11DeviceFromDXGIDevice: {e}")))?;
        let winrt_device: windows::Graphics::DirectX::Direct3D11::IDirect3DDevice = inspectable
            .cast()
            .map_err(|e| CaptureError::Os(format!("cast IDirect3DDevice: {e}")))?;

        let monitor = MonitorFromPoint(Default::default(), MONITOR_DEFAULTTOPRIMARY);
        let interop: IGraphicsCaptureItemInterop =
            windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
                .map_err(|e| CaptureError::Os(format!("capture interop factory: {e}")))?;
        if !GraphicsCaptureSession::IsSupported()
            .map_err(|e| CaptureError::Os(format!("IsSupported: {e}")))?
        {
            return Err(CaptureError::Os(
                "Windows Graphics Capture is not supported on this system".into(),
            ));
        }
        // Product path: the primary monitor (architecture §8). Window capture
        // is a later add-on (M4 局部录制候选).
        let item: GraphicsCaptureItem = interop
            .CreateForMonitor(monitor)
            .map_err(|e| CaptureError::Os(format!("CreateForMonitor: {e}")))?;
        let size = item
            .Size()
            .map_err(|e| CaptureError::Os(format!("capture item Size: {e}")))?;

        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &winrt_device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            3,
            size,
        )
        .map_err(|e| CaptureError::Os(format!("CreateFreeThreaded: {e}")))?;
        let session = pool
            .CreateCaptureSession(&item)
            .map_err(|e| CaptureError::Os(format!("CreateCaptureSession: {e}")))?;
        session
            .SetIsCursorCaptureEnabled(false)
            .map_err(|e| CaptureError::Os(format!("SetIsCursorCaptureEnabled: {e}")))?;
        // NOTE: `SetIsBorderRequired(false)` is deliberately NOT called here —
        // on AMD driver stacks (780M, Adrenalin 32.0.x) the borderless API is
        // reported to stop frame delivery entirely; the yellow border is
        // cosmetically acceptable for v0.1.

        let handler_state = Arc::new(ProcessingState {
            gpu: Mutex::new(GpuState {
                context,
                staging: None,
            }),
            sink,
            clock,
            origin,
        });
        let handler: windows::Foundation::TypedEventHandler<
            Direct3D11CaptureFramePool,
            windows::core::IInspectable,
        > = windows::Foundation::TypedEventHandler::new(
            move |pool: windows::core::Ref<Direct3D11CaptureFramePool>,
                  _args: windows::core::Ref<windows::core::IInspectable>| {
                drain_frames(pool.unwrap(), &handler_state);
                Ok(())
            },
        );
        pool.FrameArrived(&handler)
            .map_err(|e| CaptureError::Os(format!("FrameArrived: {e}")))?;
        session
            .StartCapture()
            .map_err(|e| CaptureError::Os(format!("StartCapture: {e}")))?;
        eprintln!(
            "[lumen-capture] wgc session started: {}x{}",
            size.Width, size.Height
        );

        // The handler owns the work now; this thread only watches the stop
        // flag and keeps the session objects alive.
        while !stop.load(Ordering::Acquire) {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }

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
        let frame = match pool.TryGetNextFrame() {
            Ok(frame) => frame,
            Err(_) => break, // empty buffer (null frame, S_OK-null converted)
        };
        let Ok(surface) = frame.Surface() else { break };
        let t_us = state.clock.since_us(&state.origin);
        match readback_bgra(&mut gpu, &surface) {
            Ok((bgra, width, height)) => {
                let _ = state.sink.send(WgcFrame {
                    bgra,
                    width,
                    height,
                    t_us,
                });
            }
            Err(e) => eprintln!("[lumen-capture] frame readback failed: {e}"),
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
            .map_err(|e| CaptureError::Os(format!("surface.cast(dxgi access): {e}")))?;
        let texture: ID3D11Texture2D = access
            .GetInterface()
            .map_err(|e| CaptureError::Os(format!("GetInterface(ID3D11Texture2D): {e}")))?;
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
            let mut desc = desc;
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.CPUAccessFlags = D3D11_MAP_READ.0 as u32;
            desc.MiscFlags = 0;
            desc.MipLevels = 1;
            desc.ArraySize = 1;
            desc.SampleDesc.Count = 1;
            let mut new_texture: Option<ID3D11Texture2D> = None;
            gpu.context
                .GetDevice()?
                .CreateTexture2D(&desc, None, Some(&mut new_texture))
                .map_err(|e| CaptureError::Os(format!("CreateTexture2D: {e}")))?;
            let t = new_texture.expect("texture created");
            gpu.staging = Some((t.clone(), w, h));
            t
        };

        gpu.context.CopyResource(&staging_texture, &texture);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        gpu.context
            .Map(&staging_texture, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .map_err(|e| CaptureError::Os(format!("Map staging: {e}")))?;
        let row_bytes = (w as usize) * 4;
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
