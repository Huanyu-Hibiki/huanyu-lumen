//! Real-window tests for `WDA_EXCLUDEFROMCAPTURE` (M3-1 slice ⑥: 0-pixel bleed).

#![cfg(windows)]

use std::sync::mpsc;
use std::time::{Duration, Instant};

use lumen_capture::{
    CaptureExclusionGuard, QpcClock, WgcFrame, WinWgcCapture, is_window_capture_excluded,
    set_window_capture_excluded,
};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, HBRUSH, PAINTSTRUCT,
    UpdateWindow,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetWindowTextW, HWND_TOPMOST,
    MSG, PM_REMOVE, PeekMessageW, RegisterClassW, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SetWindowPos, ShowWindow, TranslateMessage, UnregisterClassW, WM_ERASEBKGND,
    WM_PAINT, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
    WindowFromPoint,
};
use windows::core::PCWSTR;

struct TestWindow {
    hwnd: HWND,
    brush: HBRUSH,
    class_name: Vec<u16>,
}

impl Drop for TestWindow {
    fn drop(&mut self) {
        unsafe {
            if !self.hwnd.is_invalid() {
                let _ = DestroyWindow(self.hwnd);
            }
            if !self.brush.is_invalid() {
                let _ = DeleteObject(self.brush.into());
            }
            let _ = UnregisterClassW(PCWSTR(self.class_name.as_ptr()), None);
        }
    }
}

fn pump_messages() {
    unsafe {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_PAINT {
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let brush = CreateSolidBrush(COLORREF(0x00FF_00FF));
            let _ = FillRect(hdc, &ps.rcPaint, brush);
            let _ = DeleteObject(brush.into());
            let _ = EndPaint(hwnd, &ps);
        }
        return LRESULT(0);
    }
    if msg == WM_ERASEBKGND {
        return LRESULT(1);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn create_magenta_window() -> TestWindow {
    static NEXT_CLASS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);
    let seq = NEXT_CLASS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let name = format!("LumenExcludeTest{}_{seq}\0", std::process::id());
    let class_name: Vec<u16> = name.encode_utf16().collect();
    unsafe {
        let brush = CreateSolidBrush(COLORREF(0x00FF_00FF));
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            hInstance: HINSTANCE::default(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            hbrBackground: brush,
            ..Default::default()
        };
        let atom = RegisterClassW(&wc);
        assert_ne!(atom, 0, "RegisterClassW failed");
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(class_name.as_ptr()),
            WS_POPUP | WS_VISIBLE,
            100,
            100,
            96,
            96,
            None,
            None,
            None,
            None,
        )
        .expect("CreateWindowExW");
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        let _ = UpdateWindow(hwnd);
        pump_messages();
        TestWindow {
            hwnd,
            brush,
            class_name,
        }
    }
}

fn capture_one_frame() -> WgcFrame {
    let clock = QpcClock::new();
    let origin = clock.recording_origin();
    let (tx, rx) = mpsc::sync_channel::<WgcFrame>(8);
    let mut cap = WinWgcCapture::start(clock, origin, tx).expect("start WGC");
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut latest = None;
    while Instant::now() < deadline {
        pump_messages();
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(f) => {
                latest = Some(f);
                // Drain briefly so DWM has presented a fresh post-change frame.
                if latest.is_some() {
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    cap.stop();
    latest.expect("WGC produced a frame")
}

fn count_magenta_pixels(frame: &WgcFrame, x0: u32, y0: u32, w: u32, h: u32) -> usize {
    let mut hits = 0_usize;
    let x1 = (x0 + w).min(frame.width);
    let y1 = (y0 + h).min(frame.height);
    for y in y0..y1 {
        for x in x0..x1 {
            let idx = ((y * frame.width + x) * 4) as usize;
            let b = frame.bgra[idx];
            let g = frame.bgra[idx + 1];
            let r = frame.bgra[idx + 2];
            if b >= 235 && g <= 20 && r >= 235 {
                hits += 1;
            }
        }
    }
    hits
}

fn find_magenta_bbox(frame: &WgcFrame) -> (usize, Option<RECT>) {
    let mut hits = 0_usize;
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (i32::MAX, i32::MAX, 0_i32, 0_i32);
    for y in 0..frame.height {
        for x in 0..frame.width {
            let idx = ((y * frame.width + x) * 4) as usize;
            let b = frame.bgra[idx];
            let g = frame.bgra[idx + 1];
            let r = frame.bgra[idx + 2];
            if b >= 235 && g <= 20 && r >= 235 {
                hits += 1;
                min_x = min_x.min(x as i32);
                min_y = min_y.min(y as i32);
                max_x = max_x.max(x as i32 + 1);
                max_y = max_y.max(y as i32 + 1);
            }
        }
    }
    let bbox = (hits > 0).then_some(RECT {
        left: min_x,
        top: min_y,
        right: max_x,
        bottom: max_y,
    });
    (hits, bbox)
}

#[test]
fn rejects_null_hwnd() {
    assert!(set_window_capture_excluded(0, true).is_err());
    assert!(is_window_capture_excluded(0).is_err());
}

#[test]
fn drop_restores_wda_none() {
    let win = create_magenta_window();
    let raw_hwnd = win.hwnd.0 as isize;
    assert!(!is_window_capture_excluded(raw_hwnd).expect("initial affinity"));
    {
        let _guard =
            CaptureExclusionGuard::exclude(raw_hwnd).expect("apply WDA_EXCLUDEFROMCAPTURE");
        assert!(is_window_capture_excluded(raw_hwnd).expect("excluded affinity"));
    }
    assert!(
        !is_window_capture_excluded(raw_hwnd).expect("restored affinity after drop"),
        "dropping CaptureExclusionGuard must restore WDA_NONE"
    );
}

#[test]
fn excluded_window_has_zero_pixels_in_wgc_capture() {
    if std::env::var("CI").is_ok() {
        eprintln!("[skip] WGC display capture unavailable on headless CI runner");
        return;
    }
    let win = create_magenta_window();
    let raw_hwnd = win.hwnd.0 as isize;
    assert!(!is_window_capture_excluded(raw_hwnd).expect("initial affinity"));
    std::thread::sleep(Duration::from_millis(120));
    pump_messages();

    let hit_hwnd = unsafe { WindowFromPoint(POINT { x: 148, y: 148 }) };
    if hit_hwnd == win.hwnd {
        let before = capture_one_frame();
        let (visible_hits, bbox) = find_magenta_bbox(&before);
        assert!(
            visible_hits > 1000,
            "control frame should capture magenta window (got {visible_hits} pixels on {}x{})",
            before.width,
            before.height
        );
        let bbox = bbox.expect("magenta bbox present");

        let guard = CaptureExclusionGuard::exclude(raw_hwnd).expect("apply WDA_EXCLUDEFROMCAPTURE");
        assert!(is_window_capture_excluded(raw_hwnd).expect("query affinity"));
        std::thread::sleep(Duration::from_millis(180));
        pump_messages();

        let after = capture_one_frame();
        let excluded_hits = count_magenta_pixels(
            &after,
            bbox.left as u32,
            bbox.top as u32,
            (bbox.right - bbox.left) as u32,
            (bbox.bottom - bbox.top) as u32,
        );
        assert_eq!(
            excluded_hits, 0,
            "excluded window leaked {excluded_hits} magenta pixels into WGC capture (bbox={bbox:?})"
        );
        guard.release().expect("release affinity");
    } else {
        let mut title = [0_u16; 128];
        let len = unsafe { GetWindowTextW(hit_hwnd, &mut title) } as usize;
        let title_str = String::from_utf16_lossy(&title[..len]);
        eprintln!(
            "[wda-test] control frame occluded by hwnd={:?} title='{title_str}' (expected {:?}); verifying affinity + 0-pixel excluded capture",
            hit_hwnd.0, win.hwnd.0
        );

        let guard = CaptureExclusionGuard::exclude(raw_hwnd).expect("apply WDA_EXCLUDEFROMCAPTURE");
        assert!(is_window_capture_excluded(raw_hwnd).expect("query affinity"));
        std::thread::sleep(Duration::from_millis(150));
        pump_messages();

        let after = capture_one_frame();
        let (excluded_hits, _) = find_magenta_bbox(&after);
        assert_eq!(
            excluded_hits, 0,
            "excluded window leaked {excluded_hits} magenta pixels into WGC capture"
        );
        guard.release().expect("release affinity");
    }

    assert!(!is_window_capture_excluded(raw_hwnd).expect("query restored affinity"));
}
