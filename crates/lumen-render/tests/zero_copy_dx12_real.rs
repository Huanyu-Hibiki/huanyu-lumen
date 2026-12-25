//! Real D3D11 → DX12 zero-copy shared-handle NV12 import test (M4 slice ③).

#![cfg(windows)]

use lumen_ir::{Background, BackgroundKind, Canvas};
use lumen_render::{
    FrameComposer, FrameInput, Nv12Frame, OffscreenHeadlessHost, SurfaceHost, ZoomState,
};
use windows::Win32::Foundation::{CloseHandle, HMODULE};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_SHADER_RESOURCE, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_RESOURCE_MISC_SHARED,
    D3D11_RESOURCE_MISC_SHARED_NTHANDLE, D3D11_SDK_VERSION, D3D11_SUBRESOURCE_DATA,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11CreateDevice, ID3D11Device,
    ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{DXGI_SHARED_RESOURCE_READ, IDXGIResource1};
use windows::core::Interface;

const W: u32 = 320;
const H: u32 = 180;

fn sample_canvas() -> Canvas {
    Canvas {
        width: W,
        height: H,
        fps: 60,
        aspect: "16:9".into(),
        background: Background {
            kind: BackgroundKind::Gradient,
            angle_deg: 180,
            stops: vec!["#131b2e".into(), "#090d17".into()],
        },
        padding_ratio: 0.06,
        corner_radius_px: 16.0,
        shadow_intensity: 0.35,
        framing_mode: None,
    }
}

fn make_shared_tex(
    device: &ID3D11Device,
    width: u32,
    height: u32,
    format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT,
    row_pitch: u32,
    data: &[u8],
) -> (ID3D11Texture2D, windows::Win32::Foundation::HANDLE) {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: (D3D11_RESOURCE_MISC_SHARED.0 | D3D11_RESOURCE_MISC_SHARED_NTHANDLE.0) as u32,
    };
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: data.as_ptr().cast(),
        SysMemPitch: row_pitch,
        SysMemSlicePitch: 0,
    };
    let mut tex: Option<ID3D11Texture2D> = None;
    unsafe {
        device
            .CreateTexture2D(&desc, Some(&init), Some(&mut tex))
            .expect("CreateTexture2D shared");
        let tex = tex.expect("shared texture created");
        let res1: IDXGIResource1 = tex.cast().expect("cast IDXGIResource1");
        let handle = res1
            .CreateSharedHandle(
                None,
                DXGI_SHARED_RESOURCE_READ.0,
                windows::core::PCWSTR::null(),
            )
            .expect("CreateSharedHandle");
        (tex, handle)
    }
}

#[test]
fn dx12_zero_copy_shared_nv12_matches_cpu_upload_pixels() {
    let mut d3d_dev: Option<ID3D11Device> = None;
    let mut d3d_ctx: Option<ID3D11DeviceContext> = None;
    let created = unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut d3d_dev),
            None,
            Some(&mut d3d_ctx),
        )
    };
    if let Err(err) = created {
        eprintln!("[skip] no hardware D3D11 GPU available: {err}");
        return;
    }
    let d3d_dev = d3d_dev.expect("d3d11 device");
    let d3d_ctx = d3d_ctx.expect("d3d11 context");

    let y = vec![128_u8; (W * H) as usize];
    let mut uv = vec![0_u8; (W * (H / 2)) as usize];
    for px in uv.chunks_exact_mut(2) {
        px[0] = 80;
        px[1] = 176;
    }

    let (_y_tex, y_handle) = make_shared_tex(&d3d_dev, W, H, DXGI_FORMAT_R8_UNORM, W, &y);
    let (_uv_tex, uv_handle) =
        make_shared_tex(&d3d_dev, W / 2, H / 2, DXGI_FORMAT_R8G8_UNORM, W, &uv);
    unsafe { d3d_ctx.Flush() };

    let canvas = sample_canvas();
    let mut composer = FrameComposer::new_headless_dx12().expect("headless DX12 GPU");
    let mut host = OffscreenHeadlessHost::new(W, H);

    // 1. CPU upload reference frame.
    let cpu_input = FrameInput {
        canvas: &canvas,
        video: Some(Nv12Frame {
            width: W,
            height: H,
            y: &y,
            y_stride: W,
            uv: &uv,
            uv_stride: W,
        }),
        zoom: ZoomState::default(),
        viewport: None,
        cursor: None,
        webcam: None,
        camera_video: None,
        camera_matte: None,
        annotations: &[],
        subtitle: None,
    };
    host.render_frame(&mut composer, &cpu_input)
        .expect("cpu upload frame");
    let cpu_rgba = host.readback_rgba().expect("cpu readback");

    // 2. Mismatched dimensions must be rejected by GetDesc() validation.
    let mismatch = unsafe {
        composer.import_dx12_shared_nv12(W + 2, H, y_handle.0 as isize, uv_handle.0 as isize)
    };
    assert!(
        matches!(mismatch, Err(lumen_render::RenderError::InvalidVideo(_))),
        "expected InvalidVideo on mismatched shared handle dimensions"
    );

    // 3. Zero-copy DX12 NT shared-handle import (video: None).
    let shared = unsafe {
        composer.import_dx12_shared_nv12(W, H, y_handle.0 as isize, uv_handle.0 as isize)
    }
    .expect("import_dx12_shared_nv12 on DX12 adapter");
    composer.set_zero_copy_nv12(Some(shared));
    assert!(composer.zero_copy_active());

    let zc_input = FrameInput {
        canvas: &canvas,
        video: None,
        zoom: ZoomState::default(),
        viewport: None,
        cursor: None,
        webcam: None,
        camera_video: None,
        camera_matte: None,
        annotations: &[],
        subtitle: None,
    };
    host.render_frame(&mut composer, &zc_input)
        .expect("zero-copy frame");
    let zc_rgba = host.readback_rgba().expect("zero-copy readback");

    composer.set_zero_copy_nv12(None);
    assert!(!composer.zero_copy_active());
    unsafe {
        let _ = CloseHandle(y_handle);
        let _ = CloseHandle(uv_handle);
    }

    let max_delta = cpu_rgba
        .iter()
        .zip(&zc_rgba)
        .map(|(&a, &b)| (i32::from(a) - i32::from(b)).abs())
        .max()
        .unwrap_or(0);
    assert!(
        max_delta <= 1,
        "zero-copy DX12 frame differed from CPU upload by max Δ{max_delta}"
    );
}
