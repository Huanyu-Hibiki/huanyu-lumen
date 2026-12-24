//! Real Windows WGC target tests: verifies display enumeration, cropped region
//! capture dimensions, and single-window capture on a live Windows desktop.

#![cfg(windows)]

use std::sync::mpsc;
use std::time::{Duration, Instant};

use lumen_capture::{
    CaptureTarget, QpcClock, WgcFrame, WinWgcCapture, list_capture_sources, screen_map_for_target,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, InvalidateRect, PAINTSTRUCT,
    UpdateWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW,
    RegisterClassW, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SetWindowPos,
    ShowWindow, TranslateMessage, WINDOW_EX_STYLE, WNDCLASSW, WS_POPUP, WS_VISIBLE,
};
use windows::core::PCWSTR;

unsafe extern "system" fn test_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    const WM_PAINT: u32 = 0x000F;
    if msg == WM_PAINT {
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let brush = CreateSolidBrush(windows::Win32::Foundation::COLORREF(0x0044_88CC));
            let _ = FillRect(hdc, &ps.rcPaint, brush);
            let _ = DeleteObject(brush.into());
            let _ = EndPaint(hwnd, &ps);
        }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn pump_messages() {
    let mut msg = MSG::default();
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

struct OwnedTestWindow(HWND);
impl Drop for OwnedTestWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
        pump_messages();
    }
}

#[test]
fn wgc_region_target_captures_exact_cropped_dimensions() {
    if std::env::var_os("CI").is_some() {
        eprintln!("[skip] CI headless runner has no interactive WGC display");
        return;
    }
    let catalog = list_capture_sources(std::process::id());
    let Some(primary) = catalog.displays.iter().find(|d| d.is_primary) else {
        eprintln!("[skip] no primary display detected");
        return;
    };
    let target = CaptureTarget::Region {
        display_id: primary.display_id,
        x: 40,
        y: 40,
        width: 320,
        height: 180,
    };
    let map = screen_map_for_target(&target).expect("region screen map");
    let expected_w = map.width as u32;
    let expected_h = map.height as u32;
    assert_eq!(expected_w % 2, 0);
    assert_eq!(expected_h % 2, 0);

    let clock = QpcClock::new();
    let origin = clock.recording_origin();
    let (tx, rx) = mpsc::sync_channel::<WgcFrame>(8);
    let mut cap =
        WinWgcCapture::start_for_target(&target, clock, origin, tx).expect("start region WGC");
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut got = None;
    while Instant::now() < deadline {
        if let Ok(frame) = rx.recv_timeout(Duration::from_millis(200)) {
            got = Some(frame);
            break;
        }
    }
    cap.stop();

    let frame = got.expect("region WGC must deliver at least one frame");
    assert_eq!((frame.width, frame.height), (expected_w, expected_h));
    assert_eq!(
        frame.bgra.len(),
        (expected_w as usize) * (expected_h as usize) * 4
    );
    eprintln!(
        "[win_sources_real] displays={} windows={} region_captured={}x{}",
        catalog.displays.len(),
        catalog.windows.len(),
        frame.width,
        frame.height
    );
}

#[test]
fn wgc_window_target_captures_single_window_even_dimensions() {
    if std::env::var_os("CI").is_some() {
        eprintln!("[skip] CI headless runner has no interactive WGC display");
        return;
    }
    let class_name: Vec<u16> = format!("LumenWgcWinTarget{}\0", std::process::id())
        .encode_utf16()
        .collect();
    let title: Vec<u16> = "Lumen WGC Window Target\0".encode_utf16().collect();
    let win = unsafe {
        let hinst = GetModuleHandleW(None).expect("GetModuleHandleW");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(test_wnd_proc),
            hInstance: hinst.into(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);
        // Deliberately odd width/height (321x201) to prove even-dimension rounding works end-to-end.
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP | WS_VISIBLE,
            120,
            120,
            321,
            201,
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .expect("CreateWindowExW");
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let _ = UpdateWindow(hwnd);
        pump_messages();
        OwnedTestWindow(hwnd)
    };

    let window_id = win.0.0 as isize as i32 as u32;
    let target = CaptureTarget::Window {
        window_id,
        bounds_logical: None,
    };
    let map = screen_map_for_target(&target).expect("window screen map");
    assert_eq!((map.width, map.height), (320, 200));

    let clock = QpcClock::new();
    let origin = clock.recording_origin();
    let (tx, rx) = mpsc::sync_channel::<WgcFrame>(8);
    let mut cap =
        WinWgcCapture::start_for_target(&target, clock, origin, tx).expect("start window WGC");
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut got = None;
    while Instant::now() < deadline {
        pump_messages();
        if let Ok(frame) = rx.recv_timeout(Duration::from_millis(200)) {
            got = Some(frame);
            break;
        }
    }
    cap.stop();

    let frame = got.expect("window WGC must deliver at least one frame");
    assert_eq!((frame.width, frame.height), (320, 200));
    assert_eq!(frame.bgra.len(), 320 * 200 * 4);
    eprintln!(
        "[win_sources_real] window_captured={}x{}",
        frame.width, frame.height
    );
}

#[test]
fn wgc_window_target_recreates_pool_when_window_grows() {
    if std::env::var_os("CI").is_some() {
        eprintln!("[skip] CI headless runner has no interactive WGC display");
        return;
    }
    let class_name: Vec<u16> = format!("LumenWgcGrow{}\0", std::process::id())
        .encode_utf16()
        .collect();
    let title: Vec<u16> = "Lumen WGC Grow Target\0".encode_utf16().collect();
    let win = unsafe {
        let hinst = GetModuleHandleW(None).expect("GetModuleHandleW");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(test_wnd_proc),
            hInstance: hinst.into(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP | WS_VISIBLE,
            140,
            140,
            320,
            200,
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .expect("CreateWindowExW");
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let _ = UpdateWindow(hwnd);
        pump_messages();
        OwnedTestWindow(hwnd)
    };

    let target = CaptureTarget::Window {
        window_id: win.0.0 as isize as i32 as u32,
        bounds_logical: None,
    };
    let clock = QpcClock::new();
    let origin = clock.recording_origin();
    let (tx, rx) = mpsc::sync_channel::<WgcFrame>(16);
    let mut cap =
        WinWgcCapture::start_for_target(&target, clock, origin, tx).expect("start window WGC");

    let deadline = Instant::now() + Duration::from_secs(3);
    let mut initial = None;
    while Instant::now() < deadline {
        pump_messages();
        if let Ok(f) = rx.recv_timeout(Duration::from_millis(100)) {
            initial = Some(f);
            break;
        }
    }
    let first = initial.expect("initial 320x200 frame");
    assert_eq!((first.width, first.height), (320, 200));

    unsafe {
        let _ = SetWindowPos(
            win.0,
            None,
            0,
            0,
            440,
            280,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        let _ = InvalidateRect(Some(win.0), None, true);
        let _ = UpdateWindow(win.0);
    }
    pump_messages();

    let grow_deadline = Instant::now() + Duration::from_secs(3);
    let mut grown = None;
    let mut repaints = 0_u32;
    while Instant::now() < grow_deadline {
        pump_messages();
        if let Ok(f) = rx.recv_timeout(Duration::from_millis(100)) {
            if (f.width, f.height) == (440, 280) {
                grown = Some(f);
                break;
            }
        } else if repaints < 5 {
            repaints += 1;
            unsafe {
                let _ = InvalidateRect(Some(win.0), None, true);
                let _ = UpdateWindow(win.0);
            }
        }
    }
    cap.stop();
    assert!(
        grown.is_some(),
        "WGC must recreate frame pool when window grows to 440x280 (last_error={:?})",
        cap.last_error()
    );
}
