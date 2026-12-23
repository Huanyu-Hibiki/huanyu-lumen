//! D3D11 staging readback helper split from [`crate::wgc`] to stay under 400 lines.

use windows::Graphics::DirectX::Direct3D11::IDirect3DSurface;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_STAGING, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::System::WinRT::Direct3D11::IDirect3DDxgiInterfaceAccess;
use windows::core::Interface;

use crate::CaptureError;

fn os_err(ctx: &'static str) -> impl Fn(windows::core::Error) -> CaptureError {
    move |e| CaptureError::Os(format!("{ctx}: {e}"))
}

/// D3D11 immediate-context work serialized via Mutex (free-threaded device).
pub(crate) struct GpuState {
    pub(crate) context: ID3D11DeviceContext,
    pub(crate) staging: Option<(ID3D11Texture2D, u32, u32)>,
}

// SAFETY: all accesses are serialized by the Mutex in `ProcessingState`.
unsafe impl Send for GpuState {}

pub(crate) fn staging_desc_from(mut desc: D3D11_TEXTURE2D_DESC) -> D3D11_TEXTURE2D_DESC {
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

/// Copies the capture surface into a CPU staging texture and returns the
/// tightly packed BGRA bytes (honouring the device row pitch).
pub(crate) fn readback_bgra(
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
