//! Zero-copy DX12 shared-handle NV12 import for `FrameComposer` (M4 slice ③).
//!
//! Imports D3D11/MF-produced `R8_UNORM` (Y) and `R8G8_UNORM` (UV) NT shared
//! handles directly into the wgpu DX12 backend as `wgpu::Texture`s with zero
//! CPU copy and zero WGSL shader changes.

use crate::RenderError;
use crate::composer::FrameComposer;

/// Imported GPU-resident NV12 planes owned by the wgpu device.
pub struct SharedNv12Textures {
    pub width: u32,
    pub height: u32,
    pub(crate) y_tex: wgpu::Texture,
    pub(crate) uv_tex: wgpu::Texture,
}

#[cfg(windows)]
unsafe fn import_plane_tex(
    device: &wgpu::Device,
    label: &'static str,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    nt_handle: isize,
) -> Result<wgpu::Texture, RenderError> {
    use windows_dx12::Win32::Foundation::HANDLE;
    use windows_dx12::Win32::Graphics::Direct3D12::{
        D3D12_RESOURCE_DIMENSION_TEXTURE2D, ID3D12Resource,
    };
    use windows_dx12::Win32::Graphics::Dxgi::Common::{
        DXGI_FORMAT_R8_TYPELESS, DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_TYPELESS,
        DXGI_FORMAT_R8G8_UNORM,
    };

    let size = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    // SAFETY: caller satisfies the `import_dx12_shared_nv12` safety contract.
    let hal_tex = unsafe {
        device.as_hal::<wgpu::hal::api::Dx12, _, _>(|opt_dev| {
            let Some(hal_dev) = opt_dev else {
                return Err(RenderError::Unsupported(
                    "zero-copy shared handle import requires DX12 backend".into(),
                ));
            };
            let mut resource: Option<ID3D12Resource> = None;
            hal_dev
                .raw_device()
                .OpenSharedHandle(HANDLE(nt_handle as *mut _), &mut resource)
                .map_err(|e| RenderError::Gpu(format!("OpenSharedHandle({label}): {e}")))?;
            let resource = resource.ok_or_else(|| {
                RenderError::Gpu(format!("OpenSharedHandle({label}) returned null"))
            })?;
            let rdesc = resource.GetDesc();
            let format_ok = match format {
                wgpu::TextureFormat::R8Unorm => {
                    rdesc.Format == DXGI_FORMAT_R8_UNORM || rdesc.Format == DXGI_FORMAT_R8_TYPELESS
                }
                wgpu::TextureFormat::Rg8Unorm => {
                    rdesc.Format == DXGI_FORMAT_R8G8_UNORM
                        || rdesc.Format == DXGI_FORMAT_R8G8_TYPELESS
                }
                _ => false,
            };
            if rdesc.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D
                || rdesc.Width != u64::from(width)
                || rdesc.Height != height
                || rdesc.DepthOrArraySize != 1
                || rdesc.MipLevels != 1
                || !format_ok
            {
                return Err(RenderError::InvalidVideo(format!(
                    "{label}: shared resource mismatch (dim={}, {}x{}, depth={}, mips={}, fmt={})",
                    rdesc.Dimension.0,
                    rdesc.Width,
                    rdesc.Height,
                    rdesc.DepthOrArraySize,
                    rdesc.MipLevels,
                    rdesc.Format.0
                )));
            }
            Ok(wgpu::hal::dx12::Device::texture_from_raw(
                resource,
                format,
                wgpu::TextureDimension::D2,
                size,
                1,
                1,
            ))
        })
    }?;

    let desc = wgpu::TextureDescriptor {
        label: Some(label),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    };
    // SAFETY: `hal_tex` was validated against `format`, extent, mip count=1,
    // and array layers=1 on this exact DX12 device above.
    Ok(unsafe { device.create_texture_from_hal::<wgpu::hal::api::Dx12>(hal_tex, &desc) })
}

impl FrameComposer {
    /// Imports D3D11/DX12 NT shared handles for NV12 Y (`R8Unorm`) and UV
    /// (`Rg8Unorm`) planes directly onto the compositor's DX12 device.
    ///
    /// # Safety
    /// The caller must guarantee that `y_nt_handle` and `uv_nt_handle` are
    /// valid, live DXGI NT shared handles created with
    /// `DXGI_SHARED_RESOURCE_READ` on a compatible GPU adapter, and that both
    /// handles remain valid for the duration of this call.
    pub unsafe fn import_dx12_shared_nv12(
        &self,
        width: u32,
        height: u32,
        y_nt_handle: isize,
        uv_nt_handle: isize,
    ) -> Result<SharedNv12Textures, RenderError> {
        if width == 0 || height == 0 || width % 2 != 0 || height % 2 != 0 {
            return Err(RenderError::InvalidVideo(
                "zero-copy NV12 dimensions must be non-zero and even".into(),
            ));
        }
        if y_nt_handle == 0 || uv_nt_handle == 0 {
            return Err(RenderError::InvalidVideo(
                "zero-copy NT shared handles must be non-null".into(),
            ));
        }
        #[cfg(windows)]
        {
            let y_tex = unsafe {
                import_plane_tex(
                    self.device(),
                    "lumen-render.video.y.shared",
                    width,
                    height,
                    wgpu::TextureFormat::R8Unorm,
                    y_nt_handle,
                )?
            };
            let uv_tex = unsafe {
                import_plane_tex(
                    self.device(),
                    "lumen-render.video.uv.shared",
                    width / 2,
                    height / 2,
                    wgpu::TextureFormat::Rg8Unorm,
                    uv_nt_handle,
                )?
            };
            Ok(SharedNv12Textures {
                width,
                height,
                y_tex,
                uv_tex,
            })
        }
        #[cfg(not(windows))]
        {
            let _ = (y_nt_handle, uv_nt_handle);
            Err(RenderError::Unsupported(
                "DX12 shared handle import is Windows-only".into(),
            ))
        }
    }

    /// Binds (or clears) zero-copy imported NV12 textures for subsequent frames
    /// passed with `FrameInput::video = None`.
    pub fn set_zero_copy_nv12(&mut self, shared: Option<SharedNv12Textures>) {
        self.install_zero_copy_planes(shared);
    }

    /// Whether the active video planes come from zero-copy GPU import.
    pub fn zero_copy_active(&self) -> bool {
        self.has_zero_copy_planes()
    }
}
