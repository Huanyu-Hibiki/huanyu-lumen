//! Red test — `WinPreviewSurfaceHost` lifecycle on a real window (E5' channel
//! (a1)): child HWND creation, surface configuration on the composer's device,
//! one full render+present cycle, and the trait contract (live hosts reject
//! readback). The parent window is briefly visible at the screen corner —
//! the closest-to-real executable verification available, since this
//! environment cannot screen-capture its own windows (M0 handoff §4.5).
//!
//! Catches: surface configuration/resize races, adapter-for-surface wiring,
//! format selection, present-loop plumbing.
//! Misses: pixel correctness (golden images), fps/alignment (slice ⑤ real
//! measurements), WebView2 sibling composition (Tauri shell, slice ④).

#![cfg(windows)]

use lumen_ir::{Background, BackgroundKind, Canvas};
use lumen_render::{FrameInput, OffscreenHeadlessHost, SurfaceHost, WinPreviewSurfaceHost};

use windows::Win32::Foundation::{
    ERROR_CLASS_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, RegisterClassExW, SW_SHOWNOACTIVATE, ShowWindow,
    WINDOW_EX_STYLE, WNDCLASSEXW, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};
use windows::core::w;

unsafe extern "system" fn parent_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// A small visible parent window; the preview child is created inside it.
fn create_test_parent(width: i32, height: i32) -> isize {
    unsafe {
        let instance = GetModuleHandleW(None).expect("module handle");
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(parent_proc),
            hInstance: HINSTANCE(instance.0),
            lpszClassName: w!("LumenWinHostTestParent"),
            ..Default::default()
        };
        if RegisterClassExW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            panic!("RegisterClassExW failed: {:?}", GetLastError());
        }
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("LumenWinHostTestParent"),
            w!("lumen win host test"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            8,
            8,
            width,
            height,
            None,
            None,
            Some(HINSTANCE(instance.0)),
            None,
        )
        .expect("CreateWindowExW");
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        hwnd.0 as isize
    }
}

#[test]
fn win_preview_host_creates_child_presents_and_rejects_readback() {
    let parent = create_test_parent(400, 260);
    let mut host = WinPreviewSurfaceHost::new(parent).expect("windows preview host");
    let mut composer = host.build_composer().expect("composer on surface adapter");

    // Default FrameInput: background-only is enough to exercise
    // acquire → configure → compose → present on the real surface.
    let canvas = Canvas {
        width: 1920,
        height: 1080,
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
    };
    let input = FrameInput {
        canvas: &canvas,
        video: None,
        zoom: Default::default(),
        cursor: None,
        webcam: None,
    };
    host.render_frame(&mut composer, &input)
        .expect("present one frame");
    host.render_frame(&mut composer, &input)
        .expect("present second frame (configured path)");

    assert!(
        host.size().0 > 0 && host.size().1 > 0,
        "child window has a client area"
    );

    // Live hosts must reject readback (trait contract).
    let err = host
        .readback_rgba()
        .expect_err("live preview hosts do not expose readback");
    assert!(
        err.to_string().contains("readback"),
        "readback rejection message: {err}"
    );

    // Cross-check the seam shape against the offscreen adapter for contrast.
    let mut offscreen = OffscreenHeadlessHost::new(32, 32);
    offscreen
        .render_frame(&mut composer, &input)
        .expect("offscreen still works after surface composition");
}
