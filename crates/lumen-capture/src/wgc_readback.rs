//! D3D11 staging readback helper split from [`crate::wgc`] to stay under 400 lines.

use std::sync::mpsc::Receiver;

use windows::Graphics::DirectX::Direct3D11::{IDirect3DDevice, IDirect3DSurface};
use windows::Win32::Foundation::{HMODULE, RPC_E_CHANGED_MODE};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::Com::{CO_MTA_USAGE_COOKIE, CoDecrementMTAUsage, CoIncrementMTAUsage};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};
use windows::core::Interface;

use crate::CaptureError;
use crate::win_sources::CropRect;

fn os_err(ctx: &'static str) -> impl Fn(windows::core::Error) -> CaptureError {
    move |e| CaptureError::Os(format!("{ctx}: {e}"))
}

pub(crate) struct MtaUsage {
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

/// Initializes WinRT MTA apartment plus a multithread-protected D3D11 device/context
/// and its bridged WinRT `IDirect3DDevice` for WGC capture.
pub(crate) fn init_wgc_d3d11()
-> Result<(MtaUsage, ID3D11DeviceContext, IDirect3DDevice), CaptureError> {
    let hr = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    let ro_initialized = match hr {
        Ok(()) => true,
        Err(e) if e.code() == RPC_E_CHANGED_MODE => false,
        Err(e) => return Err(CaptureError::Os(format!("RoInitialize failed: {e}"))),
    };
    let cookie = unsafe { CoIncrementMTAUsage() }.map_err(os_err("CoIncrementMTAUsage"))?;
    let mta = MtaUsage {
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
        Ok((mta, context, winrt_device))
    }
}

/// Action to take for a WGC frame's reported `ContentSize`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContentSizeAction {
    /// Degenerate size (`< 2px`, e.g. minimized window): skip without reading stale pool pixels.
    SkipDegenerate,
    /// Window grew beyond the current pool texture: recreate pool at `(w, h)`.
    RecreatePool(u32, u32),
    /// Valid content size inside current pool bounds.
    Readback(u32, u32),
}

/// Classifies `frame.ContentSize()` against the current frame-pool dimensions.
/// Returns `None` only when `ContentSize()` itself failed (`Err`).
pub(crate) fn classify_content_size(
    content_size: Option<(i32, i32)>,
    pool_w: u32,
    pool_h: u32,
) -> Option<ContentSizeAction> {
    let (w, h) = content_size?;
    if w < 2 || h < 2 {
        return Some(ContentSizeAction::SkipDegenerate);
    }
    let (uw, uh) = (w as u32, h as u32);
    if uw > pool_w || uh > pool_h {
        return Some(ContentSizeAction::RecreatePool(uw, uh));
    }
    Some(ContentSizeAction::Readback(uw, uh))
}

/// D3D11 immediate-context work serialized via Mutex (free-threaded device).
pub(crate) struct GpuState {
    pub(crate) winrt_device: IDirect3DDevice,
    pub(crate) pool_size: (u32, u32),
    pub(crate) context: ID3D11DeviceContext,
    pub(crate) staging: Option<(ID3D11Texture2D, u32, u32)>,
    pub(crate) recycle_rx: Option<Receiver<Vec<u8>>>,
}

// SAFETY: all accesses are serialized by the Mutex in `ProcessingState`.
unsafe impl Send for GpuState {}

pub(crate) fn staging_desc_from(
    mut desc: D3D11_TEXTURE2D_DESC,
    width: u32,
    height: u32,
) -> D3D11_TEXTURE2D_DESC {
    desc.Width = width;
    desc.Height = height;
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

/// Computes the clamped, even-dimension `(x, y, w, h)` sub-rect to copy from a
/// `tex_w × tex_h` capture surface, honoring WGC `content_size` and optional `crop`.
pub(crate) fn resolve_copy_bounds(
    tex_w: u32,
    tex_h: u32,
    content_size: Option<(u32, u32)>,
    crop: Option<CropRect>,
) -> Result<(u32, u32, u32, u32), CaptureError> {
    let (avail_w, avail_h) = match content_size {
        Some((cw, ch)) if cw > tex_w || ch > tex_h => {
            return Err(CaptureError::Os(format!(
                "capture content size {cw}x{ch} exceeded pool surface {tex_w}x{tex_h}"
            )));
        }
        Some((cw, ch)) => (cw, ch),
        None => (tex_w, tex_h),
    };
    let (cx, cy, cw, ch) = match crop {
        Some(c) => {
            if c.x >= avail_w || c.y >= avail_h {
                return Err(CaptureError::Os(format!(
                    "crop origin ({},{}) lies outside capture surface {avail_w}x{avail_h}",
                    c.x, c.y
                )));
            }
            let w = c.width.min(avail_w - c.x) & !1;
            let h = c.height.min(avail_h - c.y) & !1;
            (c.x, c.y, w, h)
        }
        None => (0, 0, avail_w & !1, avail_h & !1),
    };
    if cw < 2 || ch < 2 {
        return Err(CaptureError::Os(format!(
            "capture surface {avail_w}x{avail_h} resolved to degenerate even bounds {cw}x{ch}"
        )));
    }
    Ok((cx, cy, cw, ch))
}

/// Copies the capture surface (or its requested [`CropRect`]) into a tightly sized
/// CPU staging texture via `CopySubresourceRegion` and returns tightly packed
/// even-dimension BGRA bytes (reusing pooled buffers to avoid `VirtualAlloc` churn).
pub(crate) fn readback_bgra(
    gpu: &mut GpuState,
    surface: &IDirect3DSurface,
    content_size: Option<(u32, u32)>,
    crop: Option<CropRect>,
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
        let (cx, cy, cw, ch) = resolve_copy_bounds(desc.Width, desc.Height, content_size, crop)?;

        let reuse = gpu
            .staging
            .as_ref()
            .is_some_and(|(_, sw, sh)| *sw == cw && *sh == ch);
        let staging_texture = if reuse {
            gpu.staging.as_ref().expect("checked").0.clone()
        } else {
            let staging_desc = staging_desc_from(desc, cw, ch);
            let mut new_texture: Option<ID3D11Texture2D> = None;
            gpu.context
                .GetDevice()?
                .CreateTexture2D(&staging_desc, None, Some(&mut new_texture))
                .map_err(os_err("CreateTexture2D"))?;
            let t = new_texture.expect("texture created");
            gpu.staging = Some((t.clone(), cw, ch));
            t
        };

        let src_box = D3D11_BOX {
            left: cx,
            top: cy,
            front: 0,
            right: cx + cw,
            bottom: cy + ch,
            back: 1,
        };
        gpu.context.CopySubresourceRegion(
            &staging_texture,
            0,
            0,
            0,
            0,
            &texture,
            0,
            Some(&src_box),
        );
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        gpu.context
            .Map(&staging_texture, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .map_err(os_err("Map staging"))?;
        let row_pitch = mapped.RowPitch as usize;
        let copy_bytes = (cw as usize).checked_mul(4);
        // Validate offset of the final accessible byte without including tail row padding.
        let last_row_end = copy_bytes.and_then(|cb| {
            (ch as usize - 1)
                .checked_mul(row_pitch)
                .and_then(|off| off.checked_add(cb))
        });
        let total_dst = copy_bytes.and_then(|b| b.checked_mul(ch as usize));
        let (Some(copy_bytes), Some(_last_row_end), Some(total_dst)) =
            (copy_bytes, last_row_end, total_dst)
        else {
            gpu.context.Unmap(&staging_texture, 0);
            return Err(CaptureError::Os("staging layout size overflow".into()));
        };
        if mapped.pData.is_null() || row_pitch < copy_bytes {
            gpu.context.Unmap(&staging_texture, 0);
            return Err(CaptureError::Os(format!(
                "Map staging returned invalid layout: null={}, row_pitch={row_pitch}, row_bytes={copy_bytes}",
                mapped.pData.is_null(),
            )));
        }
        let mut out = gpu
            .recycle_rx
            .as_ref()
            .and_then(|rx| rx.try_recv().ok())
            .unwrap_or_default();
        out.clear();
        if out.capacity() < total_dst {
            out.reserve(total_dst - out.len());
        }
        let base_ptr = mapped.pData.cast::<u8>();
        for row in 0..ch as usize {
            // Per-row slice of exact `copy_bytes`: never reads padding past the last row.
            let row_slice = std::slice::from_raw_parts(base_ptr.add(row * row_pitch), copy_bytes);
            out.extend_from_slice(row_slice);
        }
        gpu.context.Unmap(&staging_texture, 0);
        Ok((out, cw, ch))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_content_size_handles_degenerate_growth_and_normal_frames() {
        assert_eq!(classify_content_size(None, 320, 200), None);
        assert_eq!(
            classify_content_size(Some((0, 0)), 320, 200),
            Some(ContentSizeAction::SkipDegenerate)
        );
        assert_eq!(
            classify_content_size(Some((1, 200)), 320, 200),
            Some(ContentSizeAction::SkipDegenerate)
        );
        assert_eq!(
            classify_content_size(Some((-5, 100)), 320, 200),
            Some(ContentSizeAction::SkipDegenerate)
        );
        assert_eq!(
            classify_content_size(Some((440, 280)), 320, 200),
            Some(ContentSizeAction::RecreatePool(440, 280))
        );
        assert_eq!(
            classify_content_size(Some((200, 150)), 320, 200),
            Some(ContentSizeAction::Readback(200, 150))
        );
    }

    #[test]
    fn staging_desc_uses_cpu_access_read_flag_and_target_size() {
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
        let dst = staging_desc_from(src, 800, 600);
        assert_eq!((dst.Width, dst.Height), (800, 600));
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

    #[test]
    fn resolve_copy_bounds_honors_content_size_and_rejects_out_of_bounds_crop() {
        assert_eq!(
            resolve_copy_bounds(1001, 703, Some((1001, 703)), None).unwrap(),
            (0, 0, 1000, 702)
        );
        assert_eq!(
            resolve_copy_bounds(1000, 700, Some((640, 480)), None).unwrap(),
            (0, 0, 640, 480)
        );
        assert!(resolve_copy_bounds(1000, 700, Some((1200, 800)), None).is_err());
        assert!(resolve_copy_bounds(1000, 700, Some((0, 0)), None).is_err());

        let crop = CropRect {
            x: 100,
            y: 50,
            width: 800,
            height: 600,
        };
        assert_eq!(
            resolve_copy_bounds(1920, 1080, None, Some(crop)).unwrap(),
            (100, 50, 800, 600)
        );
        assert!(
            resolve_copy_bounds(
                50,
                50,
                None,
                Some(CropRect {
                    x: 100,
                    y: 10,
                    width: 200,
                    height: 200,
                })
            )
            .is_err()
        );
    }
}
